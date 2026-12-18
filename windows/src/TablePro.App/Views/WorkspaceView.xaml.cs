using System.Collections.ObjectModel;
using System.Globalization;
using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid.Model;
using TablePro.Editor;
using TablePro.Editor.Model;
using TablePro.Editor.Model.Vim;
using TablePro.Interop;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace TablePro.App.Views;

// The closing and reopening of tabs is WorkspaceTabs'; the tree, the bars and the strip's moves are drawn here.
public sealed partial class WorkspaceView : UserControl, IWorkspaceTabsView<TabViewItem>
{
    private const double SidePaneWidth = 320;
    private const double NarrowBreakpoint = 640;

    private readonly Workbench _workbench;
    private readonly OpenConnection _connection;
    private readonly WorkspaceTabs<TabViewItem> _tabs;
    private SessionShare<DatabaseSession>? _share;
    private DatabaseSession? _session;
    private ObjectCatalog? _everyObject;

    // Bumped as the catalog is dropped, so a read started before a refresh or a reconnect is not kept.
    private int _catalogGeneration;
    private bool _singleSchema;
    private string _failureDetails = string.Empty;
    private int _filterGeneration;
    private CancellationTokenSource? _filtering;

    // Schemas a refresh reads again, the next time each one opens.
    private readonly HashSet<string> _stale = [];

    // The schema and folder rows that are open, which a refresh opens again in the tree it rebuilds.
    private readonly HashSet<(ObjectNodeKind Kind, string? Schema, FolderKind? Folder)> _openRows = [];

    // Above zero while the tree clears or opens rebuilt rows, whose collapses are not the user's.
    private int _treeRebuilds;

    // What each query tab's text read at its document's version, since the session is written every few seconds.
    private readonly Dictionary<ITabContent, (long Version, LineEnding Ending, SessionTab Tab)> _snapshots = [];
    private CancellationTokenSource? _watching;
    private CancellationTokenSource? _loadingTree;
    private Windows.Foundation.Point _stripOrigin;
    private WindowId _tearOutWindow;
    private CancellationTokenSource? _recoveringHostKey;
    private HostKeyFailure? _hostKeyFailure;
    private bool _narrowLayout;
    private bool _objectsVisibleBeforeNarrow = true;

    // The pane reads one connection's runs, so a session of another id builds a new one.
    private HistoryPane? _historyPane;
    private Guid _historyConnection;
    private bool _openingHistory;
    private SavedQueriesPane? _savedPane;
    private bool _openingSaved;

    // Whether each editor held text at its last change, so Save query... follows the shown one going blank or not.
    private readonly Dictionary<SqlEditor, bool> _editorHasText = [];
    private CancellationTokenSource? _exporting;
    private string? _cueColor;

    // Where the server's databases are the catalog's schemas: the one new query tabs run in; null for the connection's.
    private string? _defaultDatabase;

    // The database the server listed as the connection's own, for a connection saved with none.
    private string? _listedOwnDatabase;
    private CancellationTokenSource? _listingDatabases;

    // One rename at a time; starting another commits this one.
    private TabRename? _renaming;

    // A caption double-click renames only the tab both presses hit, never one that slid under a closed tab's X.
    private TabViewItem? _pressedTab;

    internal WorkspaceView(Workbench workbench, OpenConnection connection)
    {
        _workbench = workbench;
        _connection = connection;
        _tabs = new WorkspaceTabs<TabViewItem>(this);
        _tabs.Emptied += (_, _) => Emptied?.Invoke(this, EventArgs.Empty);
        _pending.Changed += OnPendingChanged;
        InitializeComponent();
        DisplaySettings.FollowKeys(
            this,
            () => ToolTipService.SetToolTip(DatabaseButton, DisplaySettings.Tip(Strings.Get("DatabaseButtonTip"), "openDatabase")));
        ObjectList.ContainerContentChanging += OnObjectContainerChanging;
        for (var number = 1; number <= 9; number++)
        {
            var position = number;
            var accelerator = new KeyboardAccelerator
            {
                Key = VirtualKey.Number0 + number,
                Modifiers = VirtualKeyModifiers.Control,
            };
            accelerator.Invoked += (_, args) =>
            {
                args.Handled = SelectTab(position);
            };
            KeyboardAccelerators.Add(accelerator);
        }

        KeyboardAcceleratorPlacementMode = KeyboardAcceleratorPlacementMode.Hidden;
        ActualThemeChanged += (_, _) =>
        {
            ShowCue(_cueColor);
            UpdateTabIconColors();
        };
        ApplyPaneWidth();
        Tabs.Loaded += (_, _) => UpdateTearOut();
        // Settings can clear every connection's history while this workspace's pane shows some of it.
        Loaded += (_, _) =>
        {
            _workbench.HistoryCleared -= OnHistoryRecorded;
            _workbench.HistoryCleared += OnHistoryRecorded;
            _workbench.ScopeChanged -= OnScopeChanged;
            _workbench.ScopeChanged += OnScopeChanged;
            _workbench.SavedQueriesChanged -= OnSavedQueriesChanged;
            _workbench.SavedQueriesChanged += OnSavedQueriesChanged;
            _workbench.SettingsChanged -= OnSettingsChanged;
            _workbench.SettingsChanged += OnSettingsChanged;
            // A clear, an import or a scope change while another page showed reached no handler here, so the panes
            // read again; the every-connection list reads once, in the scope as it is now.
            if (_historyPane is { ListsEveryConnection: true })
            {
                OnScopeChanged(this, EventArgs.Empty);
            }
            else
            {
                OnHistoryRecorded(this, EventArgs.Empty);
            }

            OnSavedQueriesChanged(this, EventArgs.Empty);
            AssistantChanged();
        };
        Unloaded += (_, _) =>
        {
            _workbench.HistoryCleared -= OnHistoryRecorded;
            _workbench.ScopeChanged -= OnScopeChanged;
            _workbench.SavedQueriesChanged -= OnSavedQueriesChanged;
            _workbench.SettingsChanged -= OnSettingsChanged;
        };
        Tabs.LayoutUpdated += OnTabsLayoutUpdated;
    }

    public event EventHandler? EditRequested;

    // Another of the server's databases, where each holds schemas of its own: the window opens it beside this one.
    public event EventHandler<string>? DatabaseRequested;

    // Files dropped on an editor; the window opens a .sql file here and a database file as a connection.
    public event EventHandler<IReadOnlyList<string>>? OpenFilesRequested;

    // A .sql file opened or saved here, for File, Open recent.
    public event EventHandler<string>? FileUsed;

    public event EventHandler? CommandsChanged;

    // The user closed the last tab; a window a tab was moved into closes with it.
    public event EventHandler? Emptied;

    // Something session.json keeps changed: a tab, its text, its page, the one selected or the pane's width.
    public event EventHandler? SessionChanged;

    internal IWorkspaceHost? Host { get; set; }

    public int TabCount => Tabs.TabItems.Count;

    // A tab may leave a window that keeps another, or the window with the rail.
    public bool CanMoveActiveTab => Host is { CanMoveTabs: true } && ActiveTab is not null && (Host is { IsPrimary: true } || TabCount > 1);

    public ObservableCollection<ObjectNode> Objects { get; } = [];

    public bool IsConnected => _session is not null;

    public bool CanSwitchDatabase => _session is { Layout: not DatabaseLayout.OneDatabase };

    public bool ObjectsVisible => ObjectsPane.Visibility == Visibility.Visible;

    public bool CanReopenTab => _session is not null && _tabs.ClosedCount > 0;

    public bool HistoryVisible => SideHost.Visibility == Visibility.Visible && SideHost.Child is HistoryPane;

    public bool SavedQueriesVisible => SideHost.Visibility == Visibility.Visible && SideHost.Child is SavedQueriesPane;

    private ConnectionContext TabContext => new(_connection.Name, _connection.Origin.EngineId, _connection.Color, _connection.Database);

    // A file opened without saving gets a new id each time it opens, so only a saved connection keeps queries.
    public bool CanShowSavedQueries => _connection.ConnectionId is not null;

    // Read on every command update, so only the editor's leading blanks are read.
    public bool CanSaveQuery =>
        _session is not null
        && CanShowSavedQueries
        && ActiveTab is QueryTabView { Editor: { } editor }
        && HasText(editor.Document);

    // One export at a time, of rows the tab shows now.
    // Rows still arriving would be written as if they were all of them.
    public bool CanExport =>
        _exporting is null
        && _session is not null
        && ActiveTab is { IsRunning: false } tab
        && ResultsOf(tab)?.ShownSet is { IsFinished: true };

    // A result still arriving would be shared as if it were all of it.
    public bool CanShareResult => _session is not null && ShareSubjectOf(ActiveTab, ShareKind.Result) is not null;

    // Read on every command update, so the editor's text is read only when the share starts.
    public bool CanShareQuery => _session is not null && ActiveTab is QueryTabView;

    internal ITabContent? ActiveTab => (Tabs.SelectedItem as TabViewItem)?.Content as ITabContent;

    // The connection's colour behind the tab strip, the cue the title bar and the menu bar carry too.
    public void ShowCue(string? color)
    {
        _cueColor = color;
        ConnectionCue.Paint(Tabs, ConnectionCue.Tint(ActualTheme, color));
    }

    // Every workspace shares the width the last one was given.
    public void ApplyPaneWidth()
    {
        if (ObjectsVisible)
        {
            ObjectsColumn.Width = new GridLength(_workbench.ObjectPaneWidth);
        }
    }

    internal CredentialDialogs CredentialPrompter => new CredentialDialogs(this);

    internal async Task<SecretAnswer?> AskSecretAsync(SecretKind kind, CancellationToken cancellationToken)
    {
        PromptPurpose purpose = kind switch
        {
            SecretKind.SshPassword => new PromptPurpose.SshPassword(PromptReason.NotStored),
            SecretKind.SshPassphrase => new PromptPurpose.SshPassphrase(string.Empty, PromptReason.NotStored),
            _ => new PromptPurpose.DatabasePassword(PromptReason.NotStored),
        };
        var answer = await CredentialPrompter.PromptAsync(new CredentialPrompt(
            purpose, _connection.Name, [new PromptField(string.Empty, true)], _connection.TeamRow is null), cancellationToken)
            .ConfigureAwait(true);
        return answer is { Values.Count: 1 } ? new SecretAnswer(answer.Values[0], answer.Remember) : null;
    }

    public void Rename(string name)
    {
        if (ConnectingPanel.Visibility == Visibility.Visible)
        {
            ConnectingText.Text = Strings.Format("ConnectingTo", name);
        }
    }

    public void ShowConnecting()
    {
        WorkspaceGrid.Visibility = Visibility.Collapsed;
        FailedPanel.Visibility = Visibility.Collapsed;
        FailureBar.IsOpen = false;
        ConnectingPanel.Visibility = Visibility.Visible;
        ConnectingRing.IsActive = true;
        ConnectingText.Text = Strings.Format("ConnectingTo", _connection.Title);
        CancelConnectButton.Focus(FocusState.Programmatic);
    }

    public void ShowFailed(string message, string details)
    {
        _failureDetails = details;
        ConnectingRing.IsActive = false;
        ConnectingPanel.Visibility = Visibility.Collapsed;
        WorkspaceGrid.Visibility = Visibility.Collapsed;
        FailedPanel.Visibility = Visibility.Visible;
        EditConnectionButton.Visibility = _connection.ConnectionId is null ? Visibility.Collapsed : Visibility.Visible;
        FailureBar.Title = Strings.Format("ConnectFailedTitle", _connection.Title);
        FailureBar.Message = message;
        // Narrator reads an InfoBar when it opens, not when its text changes, so it opens again.
        FailureBar.IsOpen = false;
        FailureBar.IsOpen = true;
        RetryButton.Focus(FocusState.Programmatic);
    }

    // A workspace a tab is moved into starts with none, and reads its tree once the tab is there (Start).
    internal void ShowConnected(SessionShare<DatabaseSession> share, SessionConnection? restore, bool adopted = false)
    {
        _share = share;
        _session = share.Session;
        ForgetCatalog();
        ConnectingRing.IsActive = false;
        ConnectingPanel.Visibility = Visibility.Collapsed;
        FailedPanel.Visibility = Visibility.Collapsed;
        WorkspaceGrid.Visibility = Visibility.Visible;
        _listedOwnDatabase = null;
        if (adopted)
        {
            ShowDatabase();
            UpdateTearOut();
            CommandsChanged?.Invoke(this, EventArgs.Empty);
            return;
        }

        if (restore is not null)
        {
            _defaultDatabase = restore.DefaultDatabase;
        }

        ShowDatabase();

        // A client ended with the session it ran on, so its tab does not come back; a shell kept running and does.
        var (restored, selected) = SessionTabs.Reconnected(WithKeptShells(restore?.Tabs ?? []), restore?.SelectedTab ?? 0);

        // Tabs merged from two windows can show one table twice; each comes back. A shell kept running takes its place.
        foreach (var tab in restored)
        {
            if (tab.Kind == TabKind.Terminal)
            {
                ReturnShell();
            }
            else
            {
                Restore(tab, null);
            }
        }

        ReturnShells();

        // A definition this build cannot read again is left out, which can leave no tab at all. The index itself, not
        // Ctrl+number's rule, which reads 9 as the last tab.
        if (Tabs.TabItems.Count > 0)
        {
            Tabs.SelectedIndex = Math.Clamp(selected, 0, Tabs.TabItems.Count - 1);
        }
        else
        {
            NewQueryTab();
        }

        Start();
        if (HistoryVisible)
        {
            _ = ShowHistoryAsync(focus: false);
        }
        else if (SavedQueriesVisible)
        {
            _ = ShowSavedQueriesAsync(focus: false);
        }
    }

    public async void Start()
    {
        if (_session is not { } session)
        {
            return;
        }

        UpdateTearOut();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        WatchHealth(session);
        await LoadTreeAsync().ConfigureAwait(true);
    }

    // withWork adds each tab's pending work, which only the session file keeps.
    public SessionConnection Snapshot(SessionConnection origin, bool withWork = false)
    {
        ArgumentNullException.ThrowIfNull(origin);
        // Until it connects, the tabs it was saved with are still to come; once connected, the strip is the truth.
        if (_session is null)
        {
            return origin;
        }

        var tabs = Tabs.TabItems.OfType<TabViewItem>()
            .Select(item => item.Content)
            .OfType<ITabContent>()
            .Select(content => withWork ? content.WithPendingWork(SnapshotOf(content)) : SnapshotOf(content))
            .ToList();
        return origin with
        {
            Tabs = tabs,
            SelectedTab = Math.Max(0, Tabs.SelectedIndex),
            DefaultDatabase = _defaultDatabase,
        };
    }

    // The text is copied out again only once it changed; a rename and every other state change drop the copy.
    private SessionTab SnapshotOf(ITabContent content)
    {
        if (content.Editor?.Document is not { } document)
        {
            return content.Snapshot();
        }

        if (_snapshots.TryGetValue(content, out var kept)
            && kept.Version == document.Version
            && kept.Ending == document.LineEnding)
        {
            return kept.Tab;
        }

        var tab = content.Snapshot();
        _snapshots[content] = (document.Version, document.LineEnding, tab);
        return tab;
    }

    // A held transaction or unsaved changes the close has not been answered about.
    internal bool HasUnconfirmed(ISet<IWorkspaceTab> confirmed) => _tabs.HasUnconfirmed(confirmed) || HasPendingChanges;

    // Truncate and Drop waiting for Save are unsaved too, so sign-out and restart ask about them.
    internal PendingWork Pending()
    {
        var tabs = _tabs.Pending();
        return HasPendingChanges ? tabs with { UnsavedChanges = true } : tabs;
    }

    internal IReadOnlyList<IWorkspaceTab> RunningQueries() => _tabs.RunningQueries();

    internal bool IsBusy => _tabs.AnyRunning;

    internal void KeepClosed(IReadOnlyList<SessionTab> tabs)
    {
        _tabs.KeepClosed(tabs);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    // Without Save when the connection is being made read only.
    // The tabs first, then Truncate and Drop waiting for Save, which Don't save drops so a second ask finds none.
    internal async Task<bool> ConfirmCloseAsync(ISet<IWorkspaceTab> confirmed, bool offerSave = true) =>
        await _tabs.ConfirmCloseAsync(confirmed, offerSave).ConfigureAwait(true)
        && await ConfirmPendingAsync(offerSave).ConfigureAwait(true);

    public async Task CloseTabsAsync(bool keepClosed = false)
    {
        CancelRecovery();
        _hostKeyFailure = null;
        // A pending individual close must not create a replacement while disconnect is awaiting it.
        _share = null;
        _session = null;
        if (keepClosed)
        {
            KeepShells();
        }
        else
        {
            await CloseKeptShellsAsync().ConfigureAwait(true);
        }

        _pending.Clear();
        EndAssistant();
        _exporting?.Cancel();
        FinishRename(commit: false, focus: false);
        Tabs.CanTearOutTabs = false;
        _watching?.Cancel();
        _watching = null;
        _loadingTree?.Cancel();
        _loadingTree = null;
        _filtering?.Cancel();
        _filtering = null;
        _listingDatabases?.Cancel();
        _listingDatabases = null;
        HealthBar.IsOpen = false;
        ElsewhereBar.IsOpen = false;
        HideChangesOnConnect();
        await _tabs.CloseAllAsync(keepClosed).ConfigureAwait(true);
        Tabs.TabItems.Clear();
        _snapshots.Clear();
        Objects.Clear();
        ObjectList.ItemsSource = null;
        ForgetCatalog();
        WorkspaceGrid.Visibility = Visibility.Collapsed;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // Also how SQL from elsewhere opens in an editor: a definition's text or a run from the history.
    public void NewQueryTab(string? sql = null, string? title = null) =>
        AddQuery(sql, title ?? NextQueryTitle(), null, _defaultDatabase);

    // A definition read from another database runs there; rolledBack says the app ended in the tab's transaction.
    private void AddQuery(
        string? sql,
        string title,
        int? index,
        string? database = null,
        string? filePath = null,
        bool rolledBack = false,
        SessionTab? restored = null,
        SqlFileRead? onDisk = null)
    {
        if (_share is null)
        {
            return;
        }

        AddTab(
            new QueryTabView(
                _workbench,
                _share,
                TabContext,
                title,
                sql,
                database,
                filePath,
                rolledBack,
                restored?.FileStamp,
                restored?.FileUnsaved ?? false,
                onDisk,
                restored?.FoldedLines,
                restored?.CustomTitle,
                restored?.WrapText),
            Symbol.Document,
            index);
    }

    // The tab that has the file already comes forward; false when the workspace has no connection to open it on.
    public async Task<bool> OpenSqlFileAsync(string path)
    {
        ArgumentNullException.ThrowIfNull(path);
        if (_share is null)
        {
            return false;
        }

        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is QueryTabView { FilePath: { } open } && string.Equals(
                    Path.GetFullPath(open), Path.GetFullPath(path), StringComparison.OrdinalIgnoreCase))
            {
                Tabs.SelectedItem = item;
                return true;
            }
        }

        SqlFileRead read;
        try
        {
            // Off the UI thread, since a large script or a slow share would stall the window.
            read = await Task.Run(() => SqlFile.Read(path)).ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            var dialog = new ContentDialog
            {
                XamlRoot = XamlRoot,
                RequestedTheme = ActualTheme,
                Title = Strings.Format("FileOpenFailedTitle", Path.GetFileName(path)),
                Content = exception.Message,
                CloseButtonText = Strings.Get("Close"),
            };
            await WindowDialogs.ShowAsync(dialog, this).ConfigureAwait(true);
            return true;
        }

        if (_share is null)
        {
            return false;
        }

        AddQuery(read.Text, Path.GetFileName(path), null, _defaultDatabase, path, onDisk: read);
        FileUsed?.Invoke(this, path);
        return true;
    }

    // Per connection and the database it is in, as macOS keys a table's filter.
    private ITableFilters TableFilters =>
        _workbench.TableFilters.For(FilterConnection, _session?.Database);

    private string FilterConnection => _connection.TeamRow is { } row
        ? TableFilterMemory.ConnectionKey(row)
        : TableFilterMemory.ConnectionKey(_connection.ConnectionId, _connection.Origin.FilePath);

    // The open tab of the table is brought forward rather than a second one opened.
    private TableTabView? OpenTable(ObjectEntry entry)
    {
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is TableTabView view && view.Shows(entry.Schema, entry.Name))
            {
                Tabs.SelectedItem = item;
                return view;
            }
        }

        return AddTable(entry.Schema, entry.Name, entry.Kind, null, null);
    }

    private TableTabView? AddTable(string? schema, string name, ObjectKind kind, int? index, SessionTab? restore)
    {
        if (_share is null)
        {
            return null;
        }

        // Its first page is read when the tab first shows, so a restored session reads only the tab it shows.
        var table = new TableTabView(
            _workbench, _share, TabContext, schema, name, kind, restore, TableFilters,
            _workbench.ColumnLayouts.For(FilterConnection, _session?.Database),
            _workbench.HighlightRules.For(FilterConnection, _session?.Database));
        AddTab(table, IconOf(kind), index);
        return table;
    }

    private void AddNewTable(string? schema, int? index)
    {
        if (_share is null)
        {
            return;
        }

        var view = new NewTableTabView(_share, TabContext, schema);
        AddTab(view, IconOf(ObjectKind.Table), index);
        view.Load();
    }

    // The created table takes the new table tab's place, on its Structure, once the tree lists it.
    private async void OnTableCreated(object? sender, TableName table)
    {
        if (Tabs.TabItems.OfType<TabViewItem>().FirstOrDefault(item => ReferenceEquals(item.Content, sender)) is not { } item)
        {
            return;
        }

        await RefreshAsync().ConfigureAwait(true);
        // A tab moved to another window meanwhile is that window's now, and stays as it is.
        var index = Tabs.TabItems.IndexOf(item);
        if (index < 0 || !ReferenceEquals(item.Content, sender))
        {
            return;
        }

        // The table's tab goes in beside it first, so a window whose only tab this was never empties and closes.
        if (AddTable(table.Schema, table.Name, ObjectKind.Table, index + 1, null) is not { } created)
        {
            return;
        }

        created.ShowStructure();
        await _tabs.DiscardAsync(item).ConfigureAwait(true);
        // Removing the draft's tab moves the strip's selection, so the table's own tab is shown again.
        if (Tabs.TabItems.OfType<TabViewItem>().FirstOrDefault(tab => ReferenceEquals(tab.Content, created)) is { } shown)
        {
            Tabs.SelectedItem = shown;
        }
    }

    private async void OnTableCreatedOnClose(object? sender, EventArgs e) => await RefreshAsync().ConfigureAwait(true);

    private void OpenDefinition(ObjectEntry entry)
    {
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is DefinitionTabView view && view.Shows(entry))
            {
                Tabs.SelectedItem = item;
                return;
            }
        }

        AddDefinition(entry, null);
    }

    private void OpenKey(ObjectEntry entry)
    {
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is KeyTabView view && view.Shows(entry.Name))
            {
                Tabs.SelectedItem = item;
                return;
            }
        }

        AddKey(entry.Name, null);
    }

    private void AddKey(string key, int? index)
    {
        if (_share is null)
        {
            return;
        }

        var view = new KeyTabView(_share, TabContext, key);
        AddTab(view, IconOf(ObjectKind.Key), index);
        view.Load();
    }

    private void AddDefinition(ObjectEntry entry, int? index)
    {
        if (_share is null)
        {
            return;
        }

        var definition = new DefinitionTabView(_share, TabContext, entry);
        AddTab(definition, IconOf(entry.Kind), index);
        definition.Load();
    }

    // A restored or reopened tab; a definition this build cannot name again stays closed.
    private void Restore(SessionTab tab, int? index)
    {
        switch (tab)
        {
            case { Kind: TabKind.Table, Table: { } table }:
                AddTable(tab.Schema, table, tab.ObjectKindOr(ObjectKind.Table), index, tab);
                break;
            case { Kind: TabKind.Definition }:
                if (DefinitionTab.EntryOf(tab) is { } entry)
                {
                    AddDefinition(entry, index);
                }

                break;
            case { Kind: TabKind.Key, Table: { } key }:
                AddKey(key, index);
                break;
            case { Kind: TabKind.NewTable }:
                AddNewTable(tab.Schema, index);
                break;
            case { Kind: TabKind.Processes }:
                AddProcesses(index);
                break;
            case { Kind: TabKind.Terminal }:
                // A terminal's program ended with the tab, so a reconnect does not start another.
                break;
            default:
                AddQuery(tab.Sql, tab.Title, index, tab.Database, tab.FilePath, tab.HeldTransaction, tab);
                break;
        }
    }

    public void CloseActiveTab()
    {
        if (Tabs.SelectedItem is TabViewItem item)
        {
            _ = CloseTabAsync(item);
        }
    }

    public void ToggleObjects()
    {
        if (_narrowLayout)
        {
            return;
        }

        var show = !ObjectsVisible;
        ObjectsPane.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        ObjectsSplitter.Visibility = ObjectsPane.Visibility;
        ObjectsColumn.MinWidth = show ? ObjectPane.MinWidth : 0;
        ObjectsColumn.Width = show ? new GridLength(_workbench.ObjectPaneWidth) : new GridLength(0);
    }

    public void ReopenClosedTab()
    {
        if (_share is null || _tabs.TakeClosed() is not { } closed)
        {
            return;
        }

        // A new tab may have taken the closed one's number meanwhile, as the lowest free one.
        var tab = QueryTitles.Reopened(closed.Tab, TakenQueryTitles(), Strings.Get("QueryTabTitle"));
        Restore(tab, Math.Min(closed.Index, Tabs.TabItems.Count));
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    public async Task ToggleHistoryAsync()
    {
        if (HistoryVisible)
        {
            HideSidePane();
            return;
        }

        await ShowHistoryAsync(focus: true).ConfigureAwait(true);
    }

    // The store opens once for the app; a pane without one says the history is unavailable.
    private async Task ShowHistoryAsync(bool focus)
    {
        if (_session is not { } session || _openingHistory)
        {
            return;
        }

        var pane = _historyPane;
        if (pane is null || _historyConnection != session.Id)
        {
            _openingHistory = true;
            QueryHistory? history;
            try
            {
                history = await _workbench.GetHistoryAsync().ConfigureAwait(true);
            }
            finally
            {
                _openingHistory = false;
            }

            if (!ReferenceEquals(_session, session))
            {
                return;
            }

            // A file opened without saving gets a new id each time it opens, so its pane lists the runs of every
            // connection the active project holds.
            var connection = _connection.ConnectionId is null ? (Guid?)null : session.Id;
            var project = connection is null ? _workbench.ActiveProject : null;
            var list = history is null
                ? null
                : new HistoryList(new CoreHistoryStore(history), connection, projectId: project);
            pane = new HistoryPane(list)
            {
                CanSaveQuery = CanShowSavedQueries,
            };
            pane.OpenRequested += (_, sql) => NewQueryTab(sql);
            pane.SaveRequested += async (_, sql) => await SaveQueryAsync(sql).ConfigureAwait(true);
            pane.CloseRequested += (_, _) =>
            {
                HideSidePane();
                ActiveTab?.FocusContent();
            };
            _historyPane = pane;
            _historyConnection = session.Id;
        }

        ShowSidePane(pane);
        if (focus)
        {
            pane.FocusSearch();
        }

        await pane.RefreshAsync().ConfigureAwait(true);
    }

    public async Task ToggleSavedQueriesAsync()
    {
        if (SavedQueriesVisible)
        {
            HideSidePane();
            return;
        }

        await ShowSavedQueriesAsync(focus: true).ConfigureAwait(true);
    }

    // The store opens once for the app, in the saved queries' database; a pane without one says they are unavailable.
    private async Task ShowSavedQueriesAsync(bool focus)
    {
        if (_session is not { } session || _connection.ConnectionId is not { } connectionId || _openingSaved)
        {
            return;
        }

        var pane = _savedPane;
        if (pane is null)
        {
            _openingSaved = true;
            SavedQueries? store;
            try
            {
                store = await _workbench.GetSavedQueriesAsync().ConfigureAwait(true);
            }
            finally
            {
                _openingSaved = false;
            }

            if (!ReferenceEquals(_session, session))
            {
                return;
            }

            pane = new SavedQueriesPane(store, connectionId, () => _connection.Name, _workbench);
            pane.InsertRequested += (_, sql) => InsertQuery(sql);
            pane.OpenRequested += (_, sql) => NewQueryTab(sql);
            pane.CloseRequested += (_, _) =>
            {
                HideSidePane();
                ActiveTab?.FocusContent();
            };
            _savedPane = pane;
        }

        ShowSidePane(pane);
        await pane.RefreshAsync().ConfigureAwait(true);
        if (focus)
        {
            pane.FocusTree();
        }
    }

    // One pane at a time beside the tabs, so showing one puts the other away.
    private void ShowSidePane(UserControl pane)
    {
        SideHost.Child = pane;
        SideColumn.Width = new GridLength(SidePaneWidth);
        SideHost.Visibility = Visibility.Visible;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private void HideSidePane()
    {
        SideHost.Visibility = Visibility.Collapsed;
        SideColumn.Width = new GridLength(0);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    // Query > Save query...: the whole tab's text.
    public async Task SaveQueryAsync()
    {
        if (CanSaveQuery && ActiveTab is QueryTabView { Editor: { } editor })
        {
            await SaveQueryAsync(editor.Document.Snapshot()).ConfigureAwait(true);
        }
    }

    private async Task SaveQueryAsync(string sql)
    {
        sql = sql.Trim();
        if (_connection.ConnectionId is not { } connectionId || sql.Length == 0)
        {
            return;
        }

        if (await _workbench.GetSavedQueriesAsync().ConfigureAwait(true) is not { } store)
        {
            var dialog = new ContentDialog
            {
                RequestedTheme = ActualTheme,
                Title = Strings.Get("SavedQueriesUnavailableTitle"),
                Content = Strings.Get("SavedQueriesUnavailableMessage"),
                CloseButtonText = Strings.Get("Close"),
                DefaultButton = ContentDialogButton.Close,
            };
            await WindowDialogs.ShowAsync(dialog, this).ConfigureAwait(true);
            return;
        }

        if (await SaveQueryDialog.SaveAsync(this, store, connectionId, _connection.Name, sql).ConfigureAwait(true)
                is { } place
            && _savedPane is { } pane)
        {
            await pane.RevealAsync(place).ConfigureAwait(true);
        }
    }

    private async void OnSaveQueryRequested(object? sender, EventArgs e)
    {
        if (sender is QueryTabView { Editor: { } editor })
        {
            await SaveQueryAsync(editor.Document.Snapshot()).ConfigureAwait(true);
        }
    }

    // Insert in editor: a blank query tab takes the text, one with text gets it after a blank line, else a new tab opens.
    // It goes in as a snippet, so a saved query's fields are filled in with Tab as its keyword's are (0048).
    private void InsertQuery(string sql)
    {
        var query = ActiveTab as QueryTabView;
        var editor = query?.Editor;
        var insertion = SavedQueryText.Insertion(editor?.Document.Snapshot(), sql);
        if (query is null || editor is null || insertion.Kind == SavedQueryInsertKind.NewTab)
        {
            NewQueryTab();
            query = ActiveTab as QueryTabView;
            editor = query?.Editor;
            if (query is null || editor is null)
            {
                return;
            }
        }

        // Through the editor's model, so Undo takes it back.
        var start = insertion.Kind == SavedQueryInsertKind.Append ? editor.Document.Length : 0;
        editor.InsertSnippet(insertion.Text, start, editor.Document.Length);
        query.FocusContent();
    }

    private static bool HasText(TextDocument document)
    {
        foreach (var chunk in document.Chunks(0, document.Length))
        {
            if (!chunk.Span.IsWhiteSpace())
            {
                return true;
            }
        }

        return false;
    }

    private async void OnHistoryRecorded(object? sender, EventArgs e)
    {
        if (HistoryVisible && _historyPane is { } pane)
        {
            await pane.RefreshAsync().ConfigureAwait(true);
        }
    }

    // One connection's pane is its own whatever the project; only the every-connection list follows the scope,
    // which a move or a delete changes as a switch does.
    private async void OnScopeChanged(object? sender, EventArgs e)
    {
        if (_historyPane is { } pane)
        {
            await pane.ShowProjectAsync(_workbench.ActiveProject).ConfigureAwait(true);
        }
    }

    private async void OnSavedQueriesChanged(object? sender, EventArgs e)
    {
        if (SavedQueriesVisible && _savedPane is { } pane)
        {
            await pane.RefreshAsync().ConfigureAwait(true);
        }
    }

    private void OnOpenInEditor(object? sender, ObjectSource source) =>
        AddQuery(source.Sql, NextQueryTitle(), null, source.Database);

    // The rows the tab shows: the query's result, or the table's page, or the whole table read again.
    public async Task ExportAsync()
    {
        if (!CanExport || _share is not { } share || ActiveTab is not { } tab || ResultsOf(tab) is not { } results)
        {
            return;
        }

        var table = (tab as TableTabView)?.Model.Table;
        var plan = ExportPlan.For(table, Strings.Get("ExportResultsName"));
        if (await ExportDialog.AskAsync(this, _workbench, plan).ConfigureAwait(true) is not { } request
            || _exporting is not null
            || !ReferenceEquals(_share, share))
        {
            return;
        }

        // Read now, since the dialogs left the tab free to run again or page meanwhile.
        using var exporting = new CancellationTokenSource();
        var name = Path.GetFileName(request.Path);
        Task<long> export;
        long? total = null;
        // Reported on this thread, so the bar counts the rows written as they go.
        var progress = new Progress<long>(rows => ShowExportRows(name, rows, total));
        if (request.Scope == ExportScope.EntireTable && tab is TableTabView whole)
        {
            var sort = results.Sort is { Direction: not SortDirection.None } shown
                ? new ColumnSort(shown.Column, shown.Direction == SortDirection.Ascending)
                : null;
            total = whole.Model.Page.Total;
            export = share.Session.ExportTableAsync(
                whole.Model.Table, sort, whole.Model.Filter, request.Format, request.Csv, request.Path, progress,
                exporting.Token);
        }
        else if (results.ShownSet is { } rows)
        {
            total = rows.RowCount;
            export = share.Session.ExportRowsAsync(
                rows, results.Columns.Count, request.Format, request.Csv, table, request.Path, progress,
                exporting.Token);
        }
        else
        {
            ShowExport(InfoBarSeverity.Error, Strings.Get("ExportRowsGone"), running: false);
            return;
        }

        _exporting = exporting;
        ShowExport(InfoBarSeverity.Informational, Strings.Format("ExportRunning", name), running: true);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        try
        {
            var written = await export.ConfigureAwait(true);
            ShowExport(
                InfoBarSeverity.Success,
                Strings.Plural("ExportDone", written, written, name),
                running: false);
        }
        catch (OperationCanceledException)
        {
            ShowExport(InfoBarSeverity.Informational, Strings.Get("ExportCancelled"), running: false);
        }
        catch (TableProException exception)
        {
            ShowExport(InfoBarSeverity.Error, Strings.Error(exception.Error), running: false);
        }
        catch (ObjectDisposedException)
        {
            // A new run or a close let go of the rows as the export began.
            ShowExport(InfoBarSeverity.Error, Strings.Get("ExportRowsGone"), running: false);
        }
        finally
        {
            _exporting = null;
            CommandsChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    // One at a time with exports, so the bar and its Stop button belong to it while the rows go in.
    private async Task ImportCsvAsync(ObjectEntry entry)
    {
        if (_session is not { } session || _exporting is not null)
        {
            return;
        }

        var table = new TableName(entry.Schema, entry.Name);
        var importing = new CancellationTokenSource();
        _exporting = importing;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        try
        {
            var result = await ImportCsvDialog.RunAsync(
                    this,
                    session,
                    table,
                    rows => ShowExport(InfoBarSeverity.Informational, Strings.Format("ImportCsvRunning", rows, entry.Name), running: true),
                    importing.Token)
                .ConfigureAwait(true);
            if (result is null)
            {
                ExportBar.IsOpen = false;
                return;
            }

            ShowExport(result.Succeeded ? InfoBarSeverity.Success : InfoBarSeverity.Error, result.Message, running: false);
            if (result.TableChanged)
            {
                // Taken before the first refresh, since a tab can open, close or move while one runs.
                var views = Tabs.TabItems.OfType<TabViewItem>()
                    .Select(item => item.Content)
                    .OfType<TableTabView>()
                    .Where(view => view.Shows(entry.Schema, entry.Name))
                    .ToList();
                foreach (var view in views)
                {
                    if (Tabs.TabItems.OfType<TabViewItem>().Any(item => ReferenceEquals(item.Content, view)))
                    {
                        await view.RefreshRowsAsync().ConfigureAwait(true);
                    }
                }
            }
        }
        finally
        {
            _exporting = null;
            importing.Dispose();
            CommandsChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private void ShowExport(InfoBarSeverity severity, string message, bool running)
    {
        ExportBar.Severity = severity;
        ExportBar.Message = message;
        ExportBar.IsClosable = !running;
        ExportProgress.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        ExportProgress.IsIndeterminate = true;
        CancelExportButton.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        // A closed InfoBar keeps its margin, so the bar is collapsed while it is closed.
        ExportBar.Visibility = Visibility.Visible;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        ExportBar.IsOpen = false;
        ExportBar.IsOpen = true;
    }

    // Only the text and the bar change, so Narrator is not read the bar again for every count.
    private void ShowExportRows(string name, long rows, long? total)
    {
        if (_exporting is null || !ExportBar.IsOpen)
        {
            return;
        }

        if (total is { } all && all > 0)
        {
            ExportBar.Message = Strings.Plural("ExportRunningRowsOf", all, name, rows, all);
            ExportProgress.IsIndeterminate = false;
            ExportProgress.Maximum = all;
            ExportProgress.Value = Math.Min(rows, all);
        }
        else
        {
            ExportBar.Message = Strings.Plural("ExportRunningRows", rows, name, rows);
        }
    }

    private void OnExportBarClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        ExportBar.Visibility = Visibility.Collapsed;

    private void OnCancelExport(object sender, RoutedEventArgs e) => _exporting?.Cancel();

    public Task ShareAsync(ShareKind kind) => ShareAsync(ActiveTab, kind);

    private async Task ShareAsync(ITabContent? tab, ShareKind kind)
    {
        if (_session is null || ShareSubjectOf(tab, kind) is not { } subject)
        {
            return;
        }

        await ShareSheet.ShowAsync(this, _workbench, subject).ConfigureAwait(true);
    }

    // The menu opened on the tab shown, which is the one ExportAsync reads.
    private async void OnExportRequested(object? sender, EventArgs e)
    {
        if (ReferenceEquals(sender, ActiveTab))
        {
            await ExportAsync().ConfigureAwait(true);
        }
    }

    // A tab already showing the reference's rows comes forward; otherwise a new one opens beside the tab it came from.
    private void OnReferenceRequested(object? sender, FollowedReference.Rows reference)
    {
        if (_share is null)
        {
            return;
        }

        int? index = null;
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>().ToList())
        {
            if (item.Content is TableTabView view && view.Model.ShowsReference(reference))
            {
                view.ShowData();
                Tabs.SelectedItem = item;
                return;
            }

            if (ReferenceEquals(item.Content, sender))
            {
                index = Tabs.TabItems.IndexOf(item) + 1;
            }
        }

        AddTable(reference.Table.Schema, reference.Table.Name, ObjectKind.Table, index, TableTab.TabFor(reference));
    }

    private async void OnShareRequested(object? sender, ShareKind kind) =>
        await ShareAsync(sender as ITabContent, kind).ConfigureAwait(true);

    // A query's text, the finished rows a query tab shows, or a table's whole view, read from its first row.
    private ShareSubject? ShareSubjectOf(ITabContent? tab, ShareKind kind)
    {
        var dialect = _session?.EngineId;
        return (tab, kind) switch
        {
            (QueryTabView query, ShareKind.Query) => query.QueryToShare is var sql && !string.IsNullOrWhiteSpace(sql)
                ? ShareSubject.Query(sql, query.Title, dialect)
                : null,
            (QueryTabView { IsRunning: false, HasPendingRows: false } query, ShareKind.Result)
                when query.ResultsView.ShownSet is { IsFinished: true } rows =>
                ShareSubject.Result(query.LastStatement ?? string.Empty, query.Title, dialect, rows, query.ResultsView.Columns),
            (TableTabView { IsRunning: false, HasUnsavedChanges: false } table, ShareKind.Result)
                when table.ResultsView.ShownSet is { IsFinished: true } =>
                ShareSubject.Table(table.Title, dialect, table.Model.ReadForShareAsync),
            _ => null,
        };
    }

    private static ResultsPane? ResultsOf(ITabContent? tab) => tab switch
    {
        QueryTabView query => query.ResultsView,
        TableTabView table => table.ResultsView,
        _ => null,
    };

    public void FocusFilter()
    {
        if (!ObjectsVisible)
        {
            ToggleObjects();
        }

        ObjectFilter.Focus(FocusState.Keyboard);
    }

    public async Task RefreshAsync()
    {
        if (_session is null)
        {
            return;
        }

        ForgetCatalog();
        await LoadTreeAsync(refresh: true).ConfigureAwait(true);
    }

    // Vim's :q closes the tab it was typed in; the tab commands select as VimCommandLine.TargetTab reads them.
    private void OnTabCommandRequested(object? sender, VimExCommand command)
    {
        if (command is VimExCommand.CloseTab)
        {
            var typedIn = Tabs.TabItems.OfType<TabViewItem>().FirstOrDefault(item => ReferenceEquals(item.Content, sender));
            if (typedIn is not null)
            {
                _ = CloseTabAsync(typedIn);
            }
        }
        else if (VimCommandLine.TargetTab(command, Tabs.SelectedIndex, Tabs.TabItems.Count) is { } target)
        {
            Tabs.SelectedIndex = target;
        }
    }

    private bool SelectTab(int position)
    {
        var count = Tabs.TabItems.Count;
        if (count == 0)
        {
            return false;
        }

        // Ctrl+9 goes to the last tab, as in a browser.
        var index = position == 9 ? count - 1 : position - 1;
        if (index >= count)
        {
            return false;
        }

        Tabs.SelectedIndex = index;
        return true;
    }

    // leaving is a tab moving to another window, which keeps its number there.
    private string NextQueryTitle(QueryTabView? leaving = null) =>
        QueryTitles.Next(TakenQueryTitles(leaving), Strings.Get("QueryTabTitle"));

    // Every window of the session counts, and a typed name still holds the number it hides, so no two tabs read alike.
    private HashSet<string> TakenQueryTitles(QueryTabView? leaving = null)
    {
        IEnumerable<WorkspaceView> workspaces = _session is { } session && Host is { } host
            ? host.WorkspacesOf(session).Append(this).Distinct()
            : [this];
        var tabs = workspaces
            .SelectMany(workspace => workspace.Tabs.TabItems.OfType<TabViewItem>())
            .Select(item => item.Content)
            .OfType<QueryTabView>();
        if (leaving is not null)
        {
            tabs = tabs.Append(leaving);
        }

        var taken = new HashSet<string>(StringComparer.CurrentCulture);
        foreach (var tab in tabs)
        {
            taken.Add(tab.Title);
            taken.Add(tab.AutomaticTitle);
        }

        return taken;
    }

    private void AddTab(ITabContent content, Symbol icon, int? index = null)
    {
        var source = new SymbolIconSource { Symbol = icon };
        if (content is IPaneContent pane && ConnectionColorBrush(pane) is { } brush)
        {
            source.Foreground = brush;
        }

        var item = new TabViewItem
        {
            Header = content.Title,
            IconSource = source,
            Content = content,
        };
        Take(item, index);
    }

    private SolidColorBrush? ConnectionColorBrush(IPaneContent pane) =>
        EngineIcons.Brush(ActualTheme, pane.ConnectionColor);

    private void UpdateTabIconColors()
    {
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is not IPaneContent pane)
            {
                continue;
            }

            var brush = ConnectionColorBrush(pane);
            switch (item.IconSource)
            {
                case SymbolIconSource symbol:
                    if (brush is not null) symbol.Foreground = brush;
                    else symbol.ClearValue(SymbolIconSource.ForegroundProperty);
                    break;
                case FontIconSource font:
                    if (brush is not null) font.Foreground = brush;
                    else font.ClearValue(FontIconSource.ForegroundProperty);
                    break;
            }
        }
    }

    // The workspace whose strip a tab is in, which moves with the tab between windows.
    internal static WorkspaceView? HolderOf(TabViewItem tab) => tab.Tag as WorkspaceView;

    internal void Take(TabViewItem item, int? index = null)
    {
        item.Tag = this;
        // A tab that is not shown is out of the tree, so its questions are asked from here, as a held transaction's are.
        if (item.Content is TableTabView table)
        {
            table.DialogOwner = this;
        }

        if (item.Content is NewTableTabView newTable)
        {
            newTable.DialogOwner = this;
            newTable.Created += OnTableCreated;
            newTable.CreatedOnClose += OnTableCreatedOnClose;
        }

        item.ContextRequested += OnTabContextRequested;
        item.KeyDown += OnTabKeyDown;
        item.DoubleTapped += OnTabDoubleTapped;
        if (item.Content is ITabContent content)
        {
            content.StateChanged += OnTabStateChanged;
            if (content.Editor is { } editor)
            {
                editor.TextChanged += OnEditorTextChanged;
                editor.FoldsChanged += OnEditorFoldsChanged;
                _editorHasText[editor] = HasText(editor.Document);
            }
        }

        // A tab asks the workspace that holds it now, which a move to another window changes.
        if (item.Content is IShareSource source)
        {
            source.ShareRequested += OnShareRequested;
        }

        if (item.Content is IExportSource exports)
        {
            exports.ExportRequested += OnExportRequested;
        }

        if (item.Content is TableTabView tableTab)
        {
            tableTab.ReferenceRequested += OnReferenceRequested;
            tableTab.DraftChanged += OnEditorTextChanged;
            tableTab.SessionWriteRequested += OnSessionWriteRequested;
        }

        if (item.Content is QueryTabView query)
        {
            query.DialogOwner = this;
            query.HistoryRecorded += OnHistoryRecorded;
            query.CanSaveQuery = CanShowSavedQueries;
            query.SaveQueryRequested += OnSaveQueryRequested;
            query.OpenFilesRequested += OnOpenFilesRequested;
            query.FileSaved += OnFileSaved;
            query.RunEnded += OnRunEnded;
            query.TabCount = () => Tabs.TabItems.Count;
            query.TabCommandRequested += OnTabCommandRequested;
            AttachAssistant(query);
        }
        else if (item.Content is DefinitionTabView definition)
        {
            definition.OpenInEditorRequested += OnOpenInEditor;
        }
        else if (item.Content is TerminalTabView terminal)
        {
            terminal.NotificationSent += OnTerminalNotification;
        }

        ShowHeader(item);
        if (index is { } at && at >= 0 && at <= Tabs.TabItems.Count)
        {
            Tabs.TabItems.Insert(at, item);
        }
        else
        {
            Tabs.TabItems.Add(item);
        }

        Tabs.SelectedItem = item;
        UpdateElsewhereBar();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // The tab keeps its content, its connection and its run; only this workspace lets go of it.
    internal void Release(TabViewItem item) => Release(item, closed: false);

    // closed: the tab closed, rather than moving to another strip.
    private void Release(TabViewItem item, bool closed)
    {
        if (ReferenceEquals(_renaming?.Item, item))
        {
            // A move keeps what was typed, as focus leaving the box would.
            FinishRename(commit: !closed, focus: false);
        }

        if (ReferenceEquals(_pressedTab, item))
        {
            _pressedTab = null;
        }

        item.ContextRequested -= OnTabContextRequested;
        item.KeyDown -= OnTabKeyDown;
        item.DoubleTapped -= OnTabDoubleTapped;
        if (item.Content is ITabContent content)
        {
            content.StateChanged -= OnTabStateChanged;
            if (content.Editor is { } editor)
            {
                editor.TextChanged -= OnEditorTextChanged;
                editor.FoldsChanged -= OnEditorFoldsChanged;
                _editorHasText.Remove(editor);
            }

            _snapshots.Remove(content);
        }

        if (item.Content is IShareSource source)
        {
            source.ShareRequested -= OnShareRequested;
        }

        if (item.Content is IExportSource exports)
        {
            exports.ExportRequested -= OnExportRequested;
        }

        if (item.Content is NewTableTabView newTable)
        {
            newTable.Created -= OnTableCreated;
            newTable.CreatedOnClose -= OnTableCreatedOnClose;
        }

        if (item.Content is TableTabView tableTab)
        {
            tableTab.ReferenceRequested -= OnReferenceRequested;
            tableTab.DraftChanged -= OnEditorTextChanged;
            tableTab.SessionWriteRequested -= OnSessionWriteRequested;
        }

        if (item.Content is QueryTabView query)
        {
            query.HistoryRecorded -= OnHistoryRecorded;
            query.SaveQueryRequested -= OnSaveQueryRequested;
            query.OpenFilesRequested -= OnOpenFilesRequested;
            query.FileSaved -= OnFileSaved;
            query.RunEnded -= OnRunEnded;
            query.TabCount = static () => 0;
            query.TabCommandRequested -= OnTabCommandRequested;
            DetachAssistant(query);
        }
        else if (item.Content is DefinitionTabView definition)
        {
            definition.OpenInEditorRequested -= OnOpenInEditor;
        }
        else if (item.Content is TerminalTabView terminal)
        {
            terminal.NotificationSent -= OnTerminalNotification;
        }

        var leaving = closed ? null : item.Content as QueryTabView;
        Tabs.TabItems.Remove(item);
        // Native tear-out cannot drop back into an empty primary strip.
        if (Tabs.TabItems.Count == 0 && Host is { IsPrimary: true })
        {
            NewQueryTab(title: NextQueryTitle(leaving));
        }

        UpdateElsewhereBar();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    public void MoveActiveTabToNewWindow()
    {
        if (CanMoveActiveTab && Tabs.SelectedItem is TabViewItem item)
        {
            Host?.MoveToNewWindow(item);
        }
    }

    // Before the workspace leaves its window, while TabView can still reach the window to unmark its strip.
    public void Leave()
    {
        FinishRename(commit: true, focus: false);
        Tabs.CanTearOutTabs = false;
    }

    // A rename keeps it off: the box would be a caption, where a press drags the tab instead of placing the caret.
    internal void UpdateTearOut()
    {
        Tabs.CanTearOutTabs = false;
        if (_renaming is null && Tabs.IsLoaded && _session is not null && Host is { CanMoveTabs: true })
        {
            Tabs.CanTearOutTabs = true;
            _stripOrigin = Tabs.TransformToVisual(null).TransformPoint(default);
        }
    }

    // TabView marks its strip as the window's caption, to drag tabs out, and marks it again only when the strip
    // resizes; a bar opening above it or the object pane resizing moves it, so it is set again to mark the new place.
    private void OnTabsLayoutUpdated(object? sender, object e)
    {
        if (!Tabs.CanTearOutTabs || !Tabs.IsLoaded)
        {
            return;
        }

        var origin = Tabs.TransformToVisual(null).TransformPoint(default);
        if (!origin.Equals(_stripOrigin))
        {
            _stripOrigin = origin;
            Tabs.CanTearOutTabs = false;
            Tabs.CanTearOutTabs = true;
        }
    }

    private void OnOpenFilesRequested(object? sender, IReadOnlyList<string> paths) =>
        OpenFilesRequested?.Invoke(this, paths);

    private void OnFileSaved(object? sender, string path) => FileUsed?.Invoke(this, path);

    // A .sql file's tab is named for the file, with a dot while its text differs from the file, as Notepad marks it.
    private void ShowHeader(TabViewItem item)
    {
        if (item.Content is not ITabContent content)
        {
            return;
        }

        var dirty = content is QueryTabView { IsDirty: true };
        // A run ending during a rename would otherwise put the title back over the box.
        if (!ReferenceEquals(_renaming?.Item, item))
        {
            item.Header = dirty ? Strings.Format("TabTitleUnsaved", content.Title) : content.Title;
        }

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(item, content.Title);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetItemStatus(
            item, dirty ? Strings.Get("TabUnsavedStatus") : string.Empty);
    }

    private void OnTabStateChanged(object? sender, EventArgs e)
    {
        // A save that gave the tab a file ends the edit, since the file's name takes over.
        if (_renaming is { } renaming && ReferenceEquals(renaming.Tab, sender) && !renaming.Tab.CanRename)
        {
            FinishRename(commit: false, focus: false);
        }

        if (Tabs.TabItems.OfType<TabViewItem>().FirstOrDefault(item => ReferenceEquals(item.Content, sender)) is { } changed)
        {
            ShowHeader(changed);
        }

        // A tab's database, file and saved state change apart from its text, which is all the cached snapshot checks.
        if (sender is ITabContent content)
        {
            _snapshots.Remove(content);
        }

        UpdateElsewhereBar();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // A snapshot is kept by the text's version, which folding leaves as it was.
    private void OnEditorFoldsChanged(object? sender, EventArgs e)
    {
        if (_snapshots.Keys.FirstOrDefault(content => ReferenceEquals(content.Editor, sender)) is { } content)
        {
            _snapshots.Remove(content);
        }

        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnEditorTextChanged(object? sender, EventArgs e)
    {
        SessionChanged?.Invoke(this, EventArgs.Empty);
        if (sender is SqlEditor editor
            && _editorHasText.TryGetValue(editor, out var had)
            && HasText(editor.Document) is var has
            && has != had)
        {
            _editorHasText[editor] = has;
            if (ReferenceEquals(ActiveTab?.Editor, editor))
            {
                CommandsChanged?.Invoke(this, EventArgs.Empty);
            }
        }
    }

    private void OnSessionWriteRequested(object? sender, EventArgs e) => Host?.WriteSessionNow();

    // Built when asked for, since a menu keeps the window it first opened in and a tab can move to another.
    private void OnTabContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        // The rename box shows its own menu for its text.
        if (sender is not TabViewItem item || ReferenceEquals(_renaming?.Item, item))
        {
            return;
        }

        args.Handled = true;
        ShowTabContextMenu(item, args.TryGetPosition(item, out var point) ? point : null);
    }

    internal bool ShowTabContextMenu(Windows.Graphics.PointInt32 screenPoint)
    {
        if (TabAt(screenPoint, out _) is not { } item)
        {
            return false;
        }

        var point = XamlRoot.CoordinateConverter.ConvertScreenToLocal(screenPoint);
        ShowTabContextMenu(item, XamlRoot.Content.TransformToVisual(item).TransformPoint(point));
        return true;
    }

    // Every caption press, the window's own title bar included, which finds no tab.
    internal void TabPressed(Windows.Graphics.PointInt32 screenPoint) => _pressedTab = TabAt(screenPoint, out _);

    // A caption double-click; false leaves it to the window, which maximizes or restores.
    internal bool RenameTabAt(Windows.Graphics.PointInt32 screenPoint)
    {
        var pressed = _pressedTab;
        _pressedTab = null;
        if (TabAt(screenPoint, out var onClose) is not { Content: QueryTabView { CanRename: true } } item
            || onClose
            || !ReferenceEquals(item, pressed))
        {
            return false;
        }

        StartRenameSoon(item);
        return true;
    }

    // The tab under a point on the screen, and whether the point is on that tab's close button.
    private TabViewItem? TabAt(Windows.Graphics.PointInt32 screenPoint, out bool onClose)
    {
        onClose = false;
        if (XamlRoot is not { } root)
        {
            return null;
        }

        var point = root.CoordinateConverter.ConvertScreenToLocal(screenPoint);
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>().Where(item => item.IsLoaded))
        {
            if (BoundsOf(item).Contains(point))
            {
                onClose = Part(item, "CloseButton") is { Visibility: Visibility.Visible } close
                    && BoundsOf(close).Contains(point);
                return item;
            }
        }

        return null;
    }

    private static Windows.Foundation.Rect BoundsOf(FrameworkElement element) =>
        element.TransformToVisual(null).TransformBounds(
            new Windows.Foundation.Rect(0, 0, element.ActualWidth, element.ActualHeight));

    // TabViewItem keeps its close button as a template part, with no property to reach it.
    private static FrameworkElement? Part(DependencyObject root, string name)
    {
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            var child = VisualTreeHelper.GetChild(root, index);
            if (child is FrameworkElement element && element.Name == name)
            {
                return element;
            }

            if (Part(child, name) is { } found)
            {
                return found;
            }
        }

        return null;
    }

    private void ShowTabContextMenu(TabViewItem item, Windows.Foundation.Point? position)
    {
        Tabs.SelectedItem = item;
        var menu = new MenuFlyout();
        if (item.Content is QueryTabView { CanRename: true })
        {
            var rename = new MenuFlyoutItem
            {
                Text = Strings.Get("MenuRenameTab"),
                Icon = new SymbolIcon(Symbol.Rename),
                KeyboardAcceleratorTextOverride = Strings.Get("MenuRenameTabKeys"),
            };
            var chosen = false;
            rename.Click += (_, _) => chosen = true;
            menu.Closed += (_, _) =>
            {
                if (chosen)
                {
                    StartRenameSoon(item);
                }
            };
            menu.Items.Add(rename);
        }

        if (item.Content is QueryTabView)
        {
            var duplicate = new MenuFlyoutItem
            {
                Text = Strings.Get("MenuDuplicateTab"),
                Icon = new SymbolIcon(Symbol.Copy),
            };
            duplicate.Click += (_, _) => DuplicateTab(item);
            menu.Items.Add(duplicate);
        }

        var move = new MenuFlyoutItem
        {
            Text = Strings.Get("MenuMoveToNewWindow"),
            Icon = new SymbolIcon(Symbol.NewWindow),
            IsEnabled = CanMoveActiveTab,
        };
        move.Click += (_, _) => Host?.MoveToNewWindow(item);
        menu.Items.Add(move);
        menu.Items.Add(new MenuFlyoutSeparator());

        var close = new MenuFlyoutItem { Text = Strings.Get("MenuCloseThisTab"), Icon = new SymbolIcon(Symbol.Cancel) };
        close.Click += async (_, _) => await CloseTabAsync(item).ConfigureAwait(true);
        menu.Items.Add(close);

        var others = Tabs.TabItems.OfType<TabViewItem>().Where(t => !ReferenceEquals(t, item)).ToList();
        if (others.Count > 0)
        {
            var closeOthers = new MenuFlyoutItem { Text = Strings.Get("MenuCloseOtherTabs") };
            closeOthers.Click += async (_, _) =>
            {
                foreach (var other in others)
                {
                    await CloseTabAsync(other).ConfigureAwait(true);
                }
            };
            menu.Items.Add(closeOthers);
        }

        var index = Tabs.TabItems.IndexOf(item);
        var toRight = Tabs.TabItems.OfType<TabViewItem>().Skip(index + 1).ToList();
        if (toRight.Count > 0)
        {
            var closeRight = new MenuFlyoutItem { Text = Strings.Get("MenuCloseTabsToRight") };
            closeRight.Click += async (_, _) =>
            {
                for (var i = toRight.Count - 1; i >= 0; i--)
                {
                    await CloseTabAsync(toRight[i]).ConfigureAwait(true);
                }
            };
            menu.Items.Add(closeRight);
        }

        if (position is { } point)
        {
            menu.ShowAt(item, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(item);
        }
    }

    private void DuplicateTab(TabViewItem source)
    {
        if (source.Content is not QueryTabView query || _share is null)
        {
            return;
        }

        var index = Tabs.TabItems.IndexOf(source) + 1;
        AddQuery(
            query.Editor?.Document.Text,
            query.Title,
            index,
            query.Database);
    }

    // On the tab itself, never as an accelerator: F2 in the grid edits a cell.
    private void OnTabKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.F2
            && _renaming is null
            && sender is TabViewItem { Content: QueryTabView { CanRename: true } } item
            && ReferenceEquals(e.OriginalSource, item))
        {
            e.Handled = true;
            StartRename(item);
        }
    }

    // While tear-out is off the strip is no caption, so a double-click arrives here instead of at the window.
    private void OnTabDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (_renaming is null
            && sender is TabViewItem { Content: QueryTabView { CanRename: true } } item
            && !InButton(e.OriginalSource as DependencyObject, item))
        {
            e.Handled = true;
            StartRenameSoon(item);
        }
    }

    private static bool InButton(DependencyObject? element, DependencyObject within)
    {
        for (; element is not null && !ReferenceEquals(element, within); element = VisualTreeHelper.GetParent(element))
        {
            if (element is ButtonBase)
            {
                return true;
            }
        }

        return false;
    }

    // After the input that asked for it, so the press's or the menu's own focus change cannot close the box at once.
    private void StartRenameSoon(TabViewItem item) =>
        _ = DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => StartRename(item));

    // The header becomes a box over the title, so the name is typed where it shows.
    private void StartRename(TabViewItem item)
    {
        if (item.Content is not QueryTabView { CanRename: true } tab || !Tabs.TabItems.Contains(item))
        {
            return;
        }

        FinishRename(commit: true, focus: false);
        // Selected before the box takes focus, since a new selection focuses the tab's editor.
        Tabs.SelectedItem = item;
        var box = new TextBox
        {
            Text = tab.Title,
            PlaceholderText = tab.AutomaticTitle,
            FontSize = 12,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(6, 2, 6, 2),
            VerticalAlignment = VerticalAlignment.Center,
            IsSpellCheckEnabled = false,
            IsTextPredictionEnabled = false,
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(box, "TabRenameBox");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(box, Strings.Get("TabRenameBoxName"));
        _renaming = new TabRename(item, tab, box, item.HorizontalContentAlignment, Tabs.CanReorderTabs);
        UpdateTearOut();
        // A drag that starts in the box selects text rather than moving the tab.
        Tabs.CanReorderTabs = false;
        item.HorizontalContentAlignment = HorizontalAlignment.Stretch;
        item.Header = box;
        box.KeyDown += OnRenameKeyDown;
        box.KeyUp += OnRenameKeyUp;
        box.LostFocus += OnRenameLostFocus;
        item.UpdateLayout();
        if (box.IsLoaded)
        {
            ReadyRenameBox(box);
        }
        else
        {
            box.Loaded += OnRenameBoxLoaded;
        }
    }

    private void OnRenameBoxLoaded(object sender, RoutedEventArgs e)
    {
        var box = (TextBox)sender;
        box.Loaded -= OnRenameBoxLoaded;
        ReadyRenameBox(box);
    }

    // Watched once the seeded text is in, so only a change the user makes counts as an edit.
    private void ReadyRenameBox(TextBox box)
    {
        if (!ReferenceEquals(_renaming?.Box, box))
        {
            return;
        }

        box.TextChanging += OnRenameTextChanging;
        box.Focus(FocusState.Keyboard);
        box.SelectAll();
    }

    // Typing with focus counts even when it gives the same text back; a paste from the box's menu has no focus.
    private void OnRenameTextChanging(TextBox sender, TextBoxTextChangingEventArgs args)
    {
        if (args.IsContentChanging
            && _renaming is { } renaming
            && ReferenceEquals(renaming.Box, sender)
            && (sender.FocusState != FocusState.Unfocused || sender.Text != renaming.OpenedWith))
        {
            renaming.Edited = true;
        }
    }

    // TabViewItem moves to the next tab on an arrow the box does not take at its ends, which would end the edit.
    private void OnRenameKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (_renaming is not { } renaming || !ReferenceEquals(renaming.Box, sender))
        {
            return;
        }

        switch (e.Key)
        {
            case VirtualKey.Enter or VirtualKey.Escape:
                renaming.Pressed = e.Key;
                e.Handled = true;
                break;
            case VirtualKey.Left or VirtualKey.Right or VirtualKey.Up or VirtualKey.Down or VirtualKey.Home
                or VirtualKey.End:
                e.Handled = true;
                break;
            default:
                break;
        }
    }

    // On the key's release after its press here: the Enter that chose the menu item is released over the box.
    private void OnRenameKeyUp(object sender, KeyRoutedEventArgs e)
    {
        if (_renaming is { Pressed: { } pressed } renaming && ReferenceEquals(renaming.Box, sender) && e.Key == pressed)
        {
            e.Handled = true;
            FinishRename(commit: pressed == VirtualKey.Enter, focus: true);
        }
    }

    // Focus leaving commits, as a rename does in Windows; the box's own menu takes focus only while it shows.
    private void OnRenameLostFocus(object sender, RoutedEventArgs e)
    {
        if (_renaming is { } renaming
            && ReferenceEquals(renaming.Box, sender)
            && renaming.Box.FocusState == FocusState.Unfocused
            && renaming.Box.ContextFlyout is not { IsOpen: true }
            && renaming.Box.SelectionFlyout is not { IsOpen: true })
        {
            FinishRename(commit: true, focus: false);
        }
    }

    // A commit with no edit since the box opened keeps an automatic title automatic.
    private void FinishRename(bool commit, bool focus)
    {
        if (_renaming is not { } renaming)
        {
            return;
        }

        _renaming = null;
        var box = renaming.Box;
        box.KeyDown -= OnRenameKeyDown;
        box.KeyUp -= OnRenameKeyUp;
        box.LostFocus -= OnRenameLostFocus;
        box.TextChanging -= OnRenameTextChanging;
        box.Loaded -= OnRenameBoxLoaded;
        if (focus)
        {
            renaming.Tab.FocusContent();
        }

        renaming.Item.HorizontalContentAlignment = renaming.Alignment;
        Tabs.CanReorderTabs = renaming.Reorders;
        if (commit && renaming.Edited)
        {
            renaming.Tab.Rename(box.Text);
        }

        ShowHeader(renaming.Item);
        UpdateTearOut();
    }

    // Each press on a tab may start a drag out of the strip, so the window is asked for before any drag.
    private void OnTabTearOutWindowRequested(TabView sender, TabViewTabTearOutWindowRequestedEventArgs args)
    {
        if (Host is { } host)
        {
            _tearOutWindow = host.TearOutWindow(_connection);
            args.NewWindowId = _tearOutWindow;
        }
    }

    private void OnTabTearOutRequested(TabView sender, TabViewTabTearOutRequestedEventArgs args)
    {
        foreach (var tab in args.Tabs.OfType<TabViewItem>())
        {
            // WinUI 2.6.4 leaves this event's NewWindowId empty; retain the window supplied at drag start.
            Host?.TearOut(tab, _tearOutWindow);
        }
    }

    private void OnExternalTornOutTabsDropping(TabView sender, TabViewExternalTornOutTabsDroppingEventArgs args) =>
        args.AllowDrop = Host is { AcceptsTabs: true } && args.Tabs.OfType<TabViewItem>().All(Accepts);

    // A tab keeps the connection it was opened on, so it joins only a workspace of that connection.
    private bool Accepts(TabViewItem tab) =>
        HolderOf(tab) is { } source
        && _connection.IsSame(source._connection.Origin)
        && !(source.Host is { IsPrimary: true } && source.TabCount == 1)
        && !(tab.Content is ProcessesTabView && ProcessesItem is { } open && !ReferenceEquals(open, tab));

    private void OnExternalTornOutTabsDropped(TabView sender, TabViewExternalTornOutTabsDroppedEventArgs args)
    {
        var index = args.DropIndex;
        foreach (var tab in args.Tabs.OfType<TabViewItem>())
        {
            if (HolderOf(tab) is { } source)
            {
                // The drag can leave this strip again before the pointer is released.
                _tearOutWindow = source.XamlRoot.ContentIslandEnvironment.AppWindowId;
                source.Release(tab);
            }

            Take(tab, index++);
        }
    }

    // Closing a tab drops what was typed in its rename box.
    private Task CloseTabAsync(TabViewItem item)
    {
        if (ReferenceEquals(_renaming?.Item, item))
        {
            FinishRename(commit: false, focus: false);
        }

        return _tabs.CloseAsync(item);
    }

    IReadOnlyList<TabViewItem> IWorkspaceTabsView<TabViewItem>.Items => [.. Tabs.TabItems.OfType<TabViewItem>()];

    IWorkspaceTab? IWorkspaceTabsView<TabViewItem>.ContentOf(TabViewItem item) => item.Content as ITabContent;

    void IWorkspaceTabsView<TabViewItem>.SelectTab(TabViewItem item) => Tabs.SelectedItem = item;

    Task<bool> IWorkspaceTabsView<TabViewItem>.ConfirmCloseHeldAsync(IWorkspaceTab tab) => ConfirmCloseHeldAsync(tab);

    void IWorkspaceTabsView<TabViewItem>.Remove(TabViewItem item) => Release(item, closed: true);

    private async Task<bool> ConfirmCloseHeldAsync(IWorkspaceTab content)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = Strings.Format("CloseHeldTabTitle", content.Title),
            Content = Strings.Get("CloseHeldTabMessage"),
            PrimaryButtonText = Strings.Get("CloseHeldTabButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, this) == ContentDialogResult.Primary;
    }

    // A saved change only a new connection takes, kept back because a held transaction would go with this one.
    internal void ShowChangesOnConnect(bool asksBeforeWrites)
    {
        ChangesBar.Title = Strings.Get("ChangesOnConnectTitle");
        ChangesBar.Message = asksBeforeWrites ? Strings.Get("ChangesOnConnectAsks") : string.Empty;
        // A closed InfoBar keeps its margin, so the bar is collapsed while it is closed.
        ChangesBar.Visibility = Visibility.Visible;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        ChangesBar.IsOpen = false;
        ChangesBar.IsOpen = true;
    }

    internal void HideChangesOnConnect()
    {
        ChangesBar.IsOpen = false;
        ChangesBar.Visibility = Visibility.Collapsed;
    }

    // The tab shown names its own transaction; this bar names one another tab holds.
    private void UpdateElsewhereBar()
    {
        var tabs = new List<HeldTab>();
        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is ITabContent content)
            {
                tabs.Add(new HeldTab(content.Title, content.Transaction, ReferenceEquals(item, Tabs.SelectedItem)));
            }
        }

        if (WorkspaceNotices.Elsewhere(tabs) is not { } elsewhere)
        {
            ElsewhereBar.IsOpen = false;
            return;
        }

        var message = elsewhere.Count > 1
            ? Strings.Plural("TransactionElsewhereTabs", elsewhere.Count, elsewhere.Count)
            : Strings.Format(
                elsewhere.Transaction == TransactionState.Failed ? "TransactionElsewhereFailed" : "TransactionElsewhere",
                elsewhere.Title);
        ShowTransactionTabButton.Tag = elsewhere.Target;
        if (!ElsewhereBar.IsOpen || ElsewhereBar.Message != message)
        {
            ElsewhereBar.Message = message;
            // Narrator reads an InfoBar when it opens, not when its text changes.
            ElsewhereBar.IsOpen = false;
            ElsewhereBar.IsOpen = true;
        }
    }

    private void OnShowTransactionTab(object sender, RoutedEventArgs e)
    {
        if (ShowTransactionTabButton.Tag is int target && target < Tabs.TabItems.Count)
        {
            Tabs.SelectedIndex = target;
        }
    }

    private async void WatchHealth(DatabaseSession session)
    {
        _watching?.Cancel();
        using var watching = new CancellationTokenSource();
        _watching = watching;
        var health = session.Health;
        ShowHealth(health);
        try
        {
            while (!watching.IsCancellationRequested)
            {
                health = await session.WaitForHealthChangeAsync(health, watching.Token).ConfigureAwait(true);
                if (!ReferenceEquals(_session, session) || watching.IsCancellationRequested)
                {
                    break;
                }

                ShowHealth(health);
            }
        }
        catch (Exception exception) when (exception is TableProException or OperationCanceledException or ObjectDisposedException)
        {
            // The session closed, or the workspace stopped watching it.
        }
        finally
        {
            if (ReferenceEquals(_watching, watching))
            {
                _watching = null;
            }
        }
    }

    private void ShowHealth(SessionHealth health)
    {
        var hostKey = health is SessionHealth.Failed { Reason.HostKey: { TrustAllowed: true } failure }
            ? failure : null;
        if (hostKey != _hostKeyFailure)
        {
            CancelRecovery();
            _hostKeyFailure = hostKey;
        }

        if (WorkspaceNotices.For(health) is not { } notice)
        {
            HealthBar.IsOpen = false;
            return;
        }

        HealthBar.Severity = notice.Kind == HealthNoticeKind.Failed ? InfoBarSeverity.Error : InfoBarSeverity.Warning;
        HealthBar.Title = notice.Kind switch
        {
            HealthNoticeKind.Reconnecting => Strings.Format("HealthReconnecting", notice.Attempt),
            HealthNoticeKind.Offline => Strings.Get("HealthOffline"),
            _ => Strings.Get("HealthFailed"),
        };
        HealthBar.Message = notice.Reason is { } reason ? Strings.Error(reason) : string.Empty;
        ReconnectButton.Visibility = notice.OffersReconnect ? Visibility.Visible : Visibility.Collapsed;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        HealthBar.IsOpen = false;
        HealthBar.IsOpen = true;
    }

    internal void CancelRecovery() => _recoveringHostKey?.Cancel();

    private async void OnReconnect(object sender, RoutedEventArgs e)
    {
        var session = _session;
        if (session is null || _recoveringHostKey is not null)
        {
            return;
        }

        if (_hostKeyFailure is not { } failure || _connection.ConnectionId is not { } id)
        {
            session.Reconnect();
            return;
        }

        using var recovering = new CancellationTokenSource();
        _recoveringHostKey = recovering;
        ReconnectButton.IsEnabled = false;
        try
        {
            var snapshot = await _workbench.Library.GetSnapshotAsync().ConfigureAwait(true);
            recovering.Token.ThrowIfCancellationRequested();
            var saved = snapshot.Connections.FirstOrDefault(connection => connection.Id == id);
            if (saved is null || !await CredentialPrompter.RecoverHostKeyAsync(
                _workbench.Core, saved, failure, recovering.Token).ConfigureAwait(true))
            {
                return;
            }

            recovering.Token.ThrowIfCancellationRequested();
            if (ReferenceEquals(_session, session) && _hostKeyFailure == failure)
            {
                session.Reconnect();
            }
        }
        catch (OperationCanceledException)
        {
            // Closing the workspace or a new health state ends this recovery attempt.
        }
        catch (TableProException exception)
        {
            if (ReferenceEquals(_session, session) && !recovering.IsCancellationRequested)
            {
                HealthBar.Message = Strings.Error(exception.Error);
            }
        }
        finally
        {
            if (ReferenceEquals(_recoveringHostKey, recovering))
            {
                _recoveringHostKey = null;
                ReconnectButton.IsEnabled = true;
            }
        }
    }

    private void OnRootSizeChanged(object sender, SizeChangedEventArgs e)
    {
        var narrow = e.NewSize.Width < NarrowBreakpoint;
        if (narrow == _narrowLayout)
        {
            return;
        }

        if (narrow)
        {
            _objectsVisibleBeforeNarrow = ObjectsVisible;
        }

        _narrowLayout = narrow;
        VisualStateManager.GoToState(this, narrow ? "NarrowLayout" : "WideLayout", true);

        if (!narrow && WorkspaceGrid.Visibility == Visibility.Visible && _objectsVisibleBeforeNarrow)
        {
            ObjectsColumn.MaxWidth = ObjectPane.MaxWidth;
            ObjectsColumn.MinWidth = ObjectPane.MinWidth;
            ObjectsColumn.Width = new GridLength(_workbench.ObjectPaneWidth);
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnObjectsPaneSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (ObjectsVisible && e.NewSize.Width > 0)
        {
            _workbench.ObjectPaneWidth = ObjectPane.Clamp(e.NewSize.Width);
            SessionChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private async Task LoadTreeAsync(bool refresh = false)
    {
        var session = _session;
        if (session is null)
        {
            return;
        }

        // Each load clears the tree before it adds, so a refresh pressed again ends the load still running.
        _loadingTree?.Cancel();
        using var loading = new CancellationTokenSource();
        _loadingTree = loading;
        try
        {
            // A refresh reads the schemas again too, so one made or dropped in the editor shows.
            var schemas = refresh
                ? await session.RefreshSchemasAsync(loading.Token).ConfigureAwait(true)
                : await session.GetSchemasAsync(loading.Token).ConfigureAwait(true);
            loading.Token.ThrowIfCancellationRequested();
            var shown = schemas.Where(schema => !schema.IsSystem).ToList();
            if (shown.Count == 0)
            {
                shown = [.. schemas];
            }

            if (!refresh)
            {
                _openRows.Clear();
            }

            var wasSingleSchema = _singleSchema;
            var listedSchema = Objects.FirstOrDefault()?.Schema;
            ClearRows(Objects);
            _singleSchema = shown.Count <= 1;
            if (_singleSchema)
            {
                var objects = refresh
                    ? await session.RefreshObjectsAsync(ObjectScope.DefaultSchema, loading.Token).ConfigureAwait(true)
                    : await session.GetObjectsAsync(ObjectScope.DefaultSchema, loading.Token).ConfigureAwait(true);
                // The core may answer after the cancel, and its answer then is the replaced load's.
                loading.Token.ThrowIfCancellationRequested();
                var folders = await GroupAsync(objects).ConfigureAwait(true);
                loading.Token.ThrowIfCancellationRequested();
                AddFolders(Objects, shown.FirstOrDefault()?.Name, folders);
                // Tables opens on the first load; a refresh opens what was open.
                foreach (var folder in Objects.Where(node =>
                    refresh ? _openRows.Contains(RowKey(node)) : node.Folder?.Kind == FolderKind.Tables))
                {
                    RealizeFolder(folder);
                    folder.StartsExpanded = true;
                }

                OpenRows(Objects);
                return;
            }

            // A second schema puts schema rows above the folders, and the schema they listed stays open.
            if (refresh && wasSingleSchema
                && (listedSchema ?? shown.FirstOrDefault(schema => schema.IsDefault)?.Name) is { } kept)
            {
                _openRows.Add((ObjectNodeKind.Schema, kept, null));
            }

            foreach (var schema in shown.OrderByDescending(schema => schema.IsDefault))
            {
                if (refresh)
                {
                    _stale.Add(schema.Name);
                }

                // The default schema opens, or after a refresh each one that was open, and its objects load when it does.
                var node = new ObjectNode(ObjectNodeKind.Schema, schema.Name)
                {
                    Icon = Symbol.Folder,
                    Schema = schema.Name,
                    HasUnrealizedChildren = true,
                };
                node.StartsExpanded = refresh ? _openRows.Contains(RowKey(node)) : schema.IsDefault;
                Objects.Add(node);
            }

            OpenRows(Objects);
        }
        catch (Exception exception) when (loading.IsCancellationRequested
            && exception is OperationCanceledException or TableProException)
        {
            // A newer load, or the session closing, took over the tree.
        }
        catch (TableProException exception)
        {
            ShowListMessage(Strings.Error(exception.Error));
        }
        finally
        {
            if (ReferenceEquals(_loadingTree, loading))
            {
                _loadingTree = null;
            }
        }
    }

    // A bound TreeViewItem.IsExpanded is overwritten when the row joins the tree, so a row opens once it has loaded.
    private void OnObjectRowLoaded(object sender, RoutedEventArgs e)
    {
        if (sender is TreeViewItem row && ObjectTree.ItemFromContainer(row) is ObjectNode { StartsExpanded: true } node)
        {
            node.StartsExpanded = false;
            row.IsExpanded = true;
        }
    }

    // A rebuilt tree gives its rows the containers the old rows had, which raise no Loaded again, so the rows open here.
    // The tree sets each new row's state in a later pass, which can fold a row opened here, as HomeView.Rebuild finds,
    // so two more passes open the rows again.
    private void OpenRows(IEnumerable<ObjectNode> nodes)
    {
        var opening = nodes.Where(node => node.StartsExpanded).ToList();
        if (opening.Count == 0)
        {
            return;
        }

        _treeRebuilds++;
        Open(opening);
        Settle(2);

        void Settle(int passes)
        {
            var queued = DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                Open(opening);
                if (passes > 1)
                {
                    Settle(passes - 1);
                }
                else
                {
                    _treeRebuilds--;
                }
            });
            if (!queued)
            {
                _treeRebuilds--;
            }
        }
    }

    // A row with no container yet keeps StartsExpanded, and OnObjectRowLoaded opens it.
    private void Open(List<ObjectNode> nodes)
    {
        ObjectTree.UpdateLayout();
        foreach (var node in nodes)
        {
            if (ObjectTree.ContainerFromItem(node) is TreeViewItem row)
            {
                node.StartsExpanded = false;
                row.IsExpanded = true;
            }
        }
    }

    // Rows leaving the tree are not closed by the user, so they stay in _openRows.
    private void ClearRows(ObservableCollection<ObjectNode> rows)
    {
        _treeRebuilds++;
        try
        {
            rows.Clear();
        }
        finally
        {
            _treeRebuilds--;
        }
    }

    private static (ObjectNodeKind Kind, string? Schema, FolderKind? Folder) RowKey(ObjectNode node) =>
        (node.Kind, node.Schema, node.Folder?.Kind);

    private void OnTreeCollapsed(TreeView sender, TreeViewCollapsedEventArgs args)
    {
        if (_treeRebuilds == 0 && args.Item is ObjectNode node)
        {
            _openRows.Remove(RowKey(node));
        }
    }

    private async Task RealizeSchemaAsync(ObjectNode node)
    {
        if (_session is null || node.Schema is null)
        {
            return;
        }

        node.HasUnrealizedChildren = false;
        var scope = ObjectScope.Schema(node.Schema);
        var objects = _stale.Remove(node.Schema)
            ? await _session.RefreshObjectsAsync(scope).ConfigureAwait(true)
            : await _session.GetObjectsAsync(scope).ConfigureAwait(true);
        var folders = await GroupAsync(objects).ConfigureAwait(true);
        ClearRows(node.Children);
        AddFolders(node.Children, node.Schema, folders);
        foreach (var folder in node.Children.Where(folder => _openRows.Contains(RowKey(folder))))
        {
            RealizeFolder(folder);
            folder.StartsExpanded = true;
        }

        OpenRows(node.Children);
    }

    // A schema can hold tens of thousands of objects, and a culture-aware sort of them would stall the UI thread.
    private static Task<IReadOnlyList<ObjectFolder>> GroupAsync(IReadOnlyList<ObjectEntry> objects)
    {
        var culture = CultureInfo.CurrentCulture;
        return Task.Run(() => ObjectFolders.Group(objects, culture));
    }

    private static void AddFolders(ObservableCollection<ObjectNode> target, string? schema, IReadOnlyList<ObjectFolder> folders)
    {
        foreach (var folder in folders)
        {
            target.Add(new ObjectNode(ObjectNodeKind.Folder, Strings.Get("Folder_" + folder.Kind))
            {
                Icon = Symbol.Folder,
                Detail = folder.Objects.Count.ToString(CultureInfo.CurrentCulture),
                Schema = schema,
                Folder = folder,
                HasUnrealizedChildren = folder.Objects.Count > 0,
            });
        }
    }

    // TreeView realizes a container per item, so a folder holds its first page; the rest is a list away.
    private void RealizeFolder(ObjectNode node)
    {
        if (node.Folder is not { } folder || !node.HasUnrealizedChildren)
        {
            return;
        }

        node.HasUnrealizedChildren = false;
        foreach (var entry in folder.Objects.Take(ObjectFolders.PageSize))
        {
            node.Children.Add(MarkPending(EntryNode(entry, showSchema: false)));
        }

        if (folder.Objects.Count > ObjectFolders.PageSize)
        {
            node.Children.Add(new ObjectNode(
                ObjectNodeKind.ShowAll,
                Strings.Format("ShowAllObjects", folder.Objects.Count))
            {
                Icon = Symbol.More,
                Folder = folder,
                Schema = node.Schema,
            });
            node.Children.Add(new ObjectNode(ObjectNodeKind.FilterHint, Strings.Get("TypeToFilter"))
            {
                Icon = Symbol.Find,
            });
        }
    }

    // A row that has columns opens into its columns, indexes and foreign keys (WorkspaceView.Structure).
    private static ObjectNode EntryNode(ObjectEntry entry, bool showSchema) =>
        new(ObjectNodeKind.Item, entry.Name)
        {
            Entry = entry,
            Schema = entry.Schema,
            Detail = showSchema ? entry.Schema ?? string.Empty : string.Empty,
            Icon = IconOf(entry.Kind),
            HasUnrealizedChildren = HasStructure(entry),
        };

    // The tree's row and the object's tab show the same symbol.
    private static Symbol IconOf(ObjectKind kind) => kind switch
    {
        ObjectKind.View or ObjectKind.MaterializedView => Symbol.View,
        ObjectKind.Sequence => Symbol.Sort,
        ObjectKind.Function or ObjectKind.Procedure => Symbol.Calculator,
        ObjectKind.Trigger => Symbol.Flag,
        ObjectKind.Key => Symbol.Tag,
        _ => Symbol.ViewAll,
    };

    private async void OnTreeExpanding(TreeView sender, TreeViewExpandingEventArgs args)
    {
        if (args.Item is not ObjectNode node)
        {
            return;
        }

        if (node.Kind is ObjectNodeKind.Schema or ObjectNodeKind.Folder)
        {
            _openRows.Add(RowKey(node));
        }

        if (!node.HasUnrealizedChildren)
        {
            return;
        }

        if (node.Kind == ObjectNodeKind.Schema)
        {
            try
            {
                await RealizeSchemaAsync(node).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                node.HasUnrealizedChildren = true;
                ShowListMessage(Strings.Error(exception.Error));
            }
        }
        else if (node.Kind == ObjectNodeKind.Item)
        {
            await RealizeStructureAsync(node).ConfigureAwait(true);
        }
        else
        {
            RealizeFolder(node);
        }
    }

    private void OnTreeItemInvoked(TreeView sender, TreeViewItemInvokedEventArgs args)
    {
        if (args.InvokedItem is not ObjectNode node)
        {
            return;
        }

        switch (node.Kind)
        {
            // A table's row opens it; only its chevron opens the columns under it.
            case ObjectNodeKind.Item:
                args.Handled = true;
                Open(node);
                break;
            case ObjectNodeKind.ShowAll when node.Folder is { } folder:
                ShowList(
                    [.. folder.Objects.Select(entry => EntryNode(entry, showSchema: false))],
                    Strings.Format("FolderListHeader", Strings.Get("Folder_" + folder.Kind), folder.Objects.Count));
                break;
            case ObjectNodeKind.Column or ObjectNodeKind.Index or ObjectNodeKind.ForeignKey when node.Owner is { } owner:
                args.Handled = true;
                OpenTable(owner)?.ShowStructure();
                break;
            case ObjectNodeKind.FilterHint:
                FocusFilter();
                break;
            default:
                break;
        }
    }

    // A list item's name comes from its container, not from the template inside it.
    private static void OnObjectContainerChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (args.Item is ObjectNode node)
        {
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(args.ItemContainer, node.AccessibleName);
        }
    }

    private void OnObjectListClick(object sender, ItemClickEventArgs args)
    {
        if (args.ClickedItem is ObjectNode node)
        {
            Open(node);
        }
    }

    // Rows open a table tab, code a definition tab; a key or an unknown kind has nothing to open.
    private void Open(ObjectNode node)
    {
        if (node.Entry is not { } entry)
        {
            return;
        }

        if (ObjectFolders.HasRows(entry.Kind))
        {
            OpenTable(entry);
        }
        else if (ObjectFolders.HasDefinition(entry.Kind))
        {
            OpenDefinition(entry);
        }
        else if (entry.Kind == ObjectKind.Key)
        {
            OpenKey(entry);
        }
    }

    private void OnObjectRowContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (sender is not TreeViewItem row)
        {
            return;
        }

        switch (ObjectTree.ItemFromContainer(row))
        {
            case ObjectNode { Entry: { } entry }:
                args.Handled = true;
                ShowObjectMenu(row, entry, args);
                break;
            case ObjectNode { Kind: ObjectNodeKind.Schema, Schema: { } schema }:
                args.Handled = true;
                ShowSchemaMenu(row, schema, args, copyName: true);
                break;
            case ObjectNode { Kind: ObjectNodeKind.Column or ObjectNodeKind.Index or ObjectNodeKind.ForeignKey, Owner: { } owner } part:
                args.Handled = true;
                ShowStructureMenu(row, owner, part, args);
                break;

            // With one schema the tree shows its folders with no row of its own, so they carry its commands.
            case ObjectNode { Kind: ObjectNodeKind.Folder, Schema: { } schema } when _singleSchema:
                args.Handled = true;
                ShowSchemaMenu(row, schema, args, copyName: false);
                break;
            default:
                break;
        }
    }

    // A key asks from the focused row, which is the list item around the template, so the list takes the event.
    private void OnObjectListContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (ListItemAt(args.OriginalSource) is { } row
            && ObjectList.ItemFromContainer(row) is ObjectNode { Entry: { } entry })
        {
            args.Handled = true;
            ShowObjectMenu(row, entry, args);
        }
    }

    private static ListViewItem? ListItemAt(object? source)
    {
        var element = source as DependencyObject;
        while (element is not null and not ListViewItem)
        {
            element = VisualTreeHelper.GetParent(element);
        }

        return element as ListViewItem;
    }

    // Built when asked for, as the tab menu is, with the macOS sidebar's commands for the object's kind.
    private void ShowObjectMenu(FrameworkElement row, ObjectEntry entry, ContextRequestedEventArgs args)
    {
        var menu = new MenuFlyout();
        if (ObjectFolders.HasRows(entry.Kind))
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuOpen", Symbol.OpenFile, () => OpenTable(entry)));
            menu.Items.Add(ObjectMenuItem(
                "ObjectMenuOpenInNewTab", Symbol.NewWindow, () => AddTable(entry.Schema, entry.Name, entry.Kind, null, null)));
            menu.Items.Add(ObjectMenuItem(
                "ObjectMenuShowStructure", Symbol.List, () => OpenTable(entry)?.ShowStructure()));
            menu.Items.Add(ObjectMenuItem("ObjectMenuShowDdl", Symbol.Preview, () => OpenTable(entry)?.ShowDdl()));
            if (entry.Kind is ObjectKind.Table or ObjectKind.PartitionedTable)
            {
                menu.Items.Add(ObjectMenuItem("ObjectMenuImportCsv", Symbol.Import, async () => await ImportCsvAsync(entry).ConfigureAwait(true)));
                if (CanCreateTable)
                {
                    menu.Items.Add(ObjectMenuItem("ObjectMenuNewTable", Symbol.Add, () => NewTable(entry.Schema)));
                }
            }

            menu.Items.Add(new MenuFlyoutSeparator());
        }
        else if (ObjectFolders.HasDefinition(entry.Kind))
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuShowDdl", Symbol.Preview, () => OpenDefinition(entry)));
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        else if (entry.Kind == ObjectKind.Key)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuOpen", Symbol.OpenFile, () => OpenKey(entry)));
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        menu.Items.Add(ObjectMenuItem("ObjectMenuCopyName", Symbol.Copy, () => CopyText(entry.Name)));
        AddChangeItems(menu, entry);
        AddMaintenanceItems(menu, entry);
        ShowMenu(menu, row, args);
    }

    // A schema row is a database where the server's databases are its schemas, as MySQL's are.
    private void ShowSchemaMenu(FrameworkElement row, string schema, ContextRequestedEventArgs args, bool copyName)
    {
        var menu = new MenuFlyout();
        var abilities = Abilities;
        if (abilities.CreateTable)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuNewTable", Symbol.Add, () => NewTable(schema)));
        }

        if (_session is { Layout: DatabaseLayout.AsSchemas } session)
        {
            if (abilities.CreateDatabase)
            {
                menu.Items.Add(ObjectMenuItem(
                    abilities.Keyspaces ? "ObjectMenuNewKeyspace" : "ObjectMenuNewDatabase",
                    Symbol.Add,
                    async () => await NewDatabaseAsync().ConfigureAwait(true)));
            }

            if (abilities.DropDatabase && Droppable(session, schema))
            {
                menu.Items.Add(NamedMenuItem(
                    abilities.Keyspaces ? "ObjectMenuDropKeyspace" : "ObjectMenuDropDatabase",
                    schema,
                    async () => await DropDatabaseAsync(schema).ConfigureAwait(true)));
            }
        }
        else if (_session is { } other)
        {
            if (abilities.CreateSchema)
            {
                menu.Items.Add(ObjectMenuItem("ObjectMenuNewSchema", Symbol.Add, async () => await NewSchemaAsync().ConfigureAwait(true)));
            }

            if (abilities.DropSchema && !other.ProtectsSchema(schema))
            {
                menu.Items.Add(NamedMenuItem(
                    "ObjectMenuDropSchema", schema, async () => await DropSchemaAsync(schema).ConfigureAwait(true)));
            }
        }

        menu.Items.Add(ObjectMenuItem("ObjectMenuERDiagram", Symbol.PreviewLink, () => OpenDiagram(schema)));
        AddTransferItems(menu, schema, schemaRow: copyName);
        if (copyName)
        {
            if (menu.Items.Count > 0)
            {
                menu.Items.Add(new MenuFlyoutSeparator());
            }

            menu.Items.Add(ObjectMenuItem("ObjectMenuCopyName", Symbol.Copy, () => CopyText(schema)));
        }

        if (menu.Items.Count > 0)
        {
            ShowMenu(menu, row, args);
        }
    }

    // Never the engine's own, nor the one this window is in, as macOS offers a drop. A server can resolve the name the
    // connection gave in another case, so case is ignored.
    private bool Droppable(DatabaseSession session, string database) =>
        !session.ProtectsDatabase(database)
        && !string.Equals(database, CurrentDatabase, StringComparison.OrdinalIgnoreCase)
        && !string.Equals(database, session.Database, StringComparison.OrdinalIgnoreCase)
        && !string.Equals(database, _listedOwnDatabase, StringComparison.OrdinalIgnoreCase);

    private static void ShowMenu(MenuFlyout menu, FrameworkElement row, ContextRequestedEventArgs args)
    {
        if (args.TryGetPosition(row, out var point))
        {
            menu.ShowAt(row, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(row);
        }
    }

    private static MenuFlyoutItem NamedMenuItem(string text, string name, Action invoke)
    {
        var item = new MenuFlyoutItem { Text = Strings.Format(text, name), Icon = new SymbolIcon(Symbol.Delete) };
        item.Click += (_, _) => invoke();
        return item;
    }

    private static MenuFlyoutItem ObjectMenuItem(string text, Symbol icon, Action invoke)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get(text), Icon = new SymbolIcon(icon) };
        item.Click += (_, _) => invoke();
        return item;
    }

    internal static void CopyText(string text)
    {
        var package = new DataPackage();
        package.SetText(text);
        try
        {
            Clipboard.SetContent(package);
            Clipboard.Flush();
        }
        catch (COMException)
        {
            // Another program holds the clipboard open; copying again works once it lets go.
        }
    }

    // Each keystroke scans the catalog on the thread pool and stops the scan it replaces.
    private async void OnFilterChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        var text = sender.Text;
        var generation = ++_filterGeneration;
        _filtering?.Cancel();
        _filtering = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            ShowTree();
            return;
        }

        if (_session is not { } session)
        {
            return;
        }

        using var filtering = new CancellationTokenSource();
        _filtering = filtering;
        try
        {
            var catalog = _everyObject;
            while (catalog is null)
            {
                var reading = _catalogGeneration;
                var objects = await session
                    .GetObjectsAsync(_singleSchema ? ObjectScope.DefaultSchema : ObjectScope.AllSchemas)
                    .ConfigureAwait(true);
                var culture = CultureInfo.CurrentCulture;
                var read = await Task.Run(() => new ObjectCatalog(objects, culture)).ConfigureAwait(true);
                if (filtering.IsCancellationRequested || !ReferenceEquals(_session, session))
                {
                    return;
                }

                // A refresh during the read dropped the catalog, so the one it reads now is the one to keep.
                if (reading == _catalogGeneration)
                {
                    catalog = _everyObject ??= read;
                }
            }

            // Typing on while the catalog loads leaves only the newest text to show.
            if (generation != _filterGeneration)
            {
                return;
            }

            var showSchema = !_singleSchema;
            var token = filtering.Token;
            var nodes = await Task.Run(
                    () => catalog.Filter(text, token).Select(entry => EntryNode(entry, showSchema)).ToList(),
                    token)
                .ConfigureAwait(true);
            if (generation != _filterGeneration || token.IsCancellationRequested)
            {
                return;
            }

            ShowList(nodes, Strings.Format("FilterMatches", nodes.Count));
        }
        catch (OperationCanceledException) when (filtering.IsCancellationRequested)
        {
            // A newer keystroke took over the list.
        }
        catch (TableProException exception)
        {
            ShowListMessage(Strings.Error(exception.Error));
        }
        finally
        {
            if (ReferenceEquals(_filtering, filtering))
            {
                _filtering = null;
            }
        }
    }

    private void ForgetCatalog()
    {
        _everyObject = null;
        _catalogGeneration++;
    }

    private void OnBackToTree(object sender, RoutedEventArgs e)
    {
        ObjectFilter.Text = string.Empty;
        ShowTree();
        ObjectTree.Focus(FocusState.Keyboard);
    }

    private void ShowTree()
    {
        ObjectList.ItemsSource = null;
        ObjectList.Visibility = Visibility.Collapsed;
        ListHeader.Visibility = Visibility.Collapsed;
        NoMatchesText.Visibility = Visibility.Collapsed;
        ObjectTree.Visibility = Visibility.Visible;
    }

    private void ShowList(List<ObjectNode> nodes, string header)
    {
        foreach (var node in nodes)
        {
            MarkPending(node);
        }

        ObjectTree.Visibility = Visibility.Collapsed;
        ObjectList.ItemsSource = nodes;
        ObjectList.Visibility = nodes.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        NoMatchesText.Text = Strings.Get("NoMatches");
        NoMatchesText.Visibility = nodes.Count > 0 ? Visibility.Collapsed : Visibility.Visible;
        ListHeaderText.Text = header;
        ListHeader.Visibility = Visibility.Visible;
    }

    private void ShowListMessage(string message)
    {
        NoMatchesText.Text = message;
        NoMatchesText.Visibility = Visibility.Visible;
    }

    private void OnAddTab(TabView sender, object args) => NewQueryTab();

    // Ctrl+K: the database menu, from the pane, which opens for it.
    public void OpenDatabaseMenu()
    {
        if (!CanSwitchDatabase)
        {
            return;
        }

        if (!ObjectsVisible)
        {
            ToggleObjects();
        }

        _ = ShowDatabaseMenuAsync();
    }

    // The tab's database, else the connection's: the name it was opened with, or the one the server calls its own.
    private string? CurrentDatabase =>
        (_session is { Layout: DatabaseLayout.AsSchemas } ? _defaultDatabase : null)
        ?? _session?.Database
        ?? _listedOwnDatabase;

    private void ShowDatabase()
    {
        if (_session is not { Layout: not DatabaseLayout.OneDatabase } session)
        {
            DatabaseButton.Visibility = Visibility.Collapsed;
            return;
        }

        var current = CurrentDatabase;
        DatabaseButton.Visibility = Visibility.Visible;
        DatabaseButtonText.Text = current ?? Strings.Get("DatabaseNone");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(
            DatabaseButton, Strings.Format("DatabaseButtonName", current ?? Strings.Get("DatabaseNone")));
        if (current is null)
        {
            _ = LearnOwnDatabaseAsync(session);
        }
    }

    // A connection saved with no database is in the one the server gives the login, which the listing marks.
    private async Task LearnOwnDatabaseAsync(DatabaseSession session)
    {
        try
        {
            var databases = await session.GetDatabasesAsync().ConfigureAwait(true);
            if (ReferenceEquals(_session, session)
                && databases.FirstOrDefault(database => database.IsDefault) is { } own)
            {
                _listedOwnDatabase = own.Name;
                ShowDatabase();
            }
        }
        catch (TableProException)
        {
            // The button still lists the databases when opened, and names none until then.
        }
    }

    private async void OnDatabaseButtonClick(object sender, RoutedEventArgs e) => await ShowDatabaseMenuAsync();

    // Read from the server each time, so a database made or dropped since is there, the user's first, then the engine's.
    private async Task ShowDatabaseMenuAsync()
    {
        if (_session is not { } session)
        {
            return;
        }

        _listingDatabases?.Cancel();
        using var listing = new CancellationTokenSource();
        _listingDatabases = listing;
        IReadOnlyList<SchemaEntry> databases;
        try
        {
            databases = await session.GetDatabasesAsync(listing.Token).ConfigureAwait(true);
        }
        catch (OperationCanceledException)
        {
            return;
        }
        catch (TableProException exception)
        {
            ShowListMessage(Strings.Error(exception.Error));
            return;
        }
        finally
        {
            if (ReferenceEquals(_listingDatabases, listing))
            {
                _listingDatabases = null;
            }
        }

        if (!ReferenceEquals(_session, session) || !DatabaseButton.IsLoaded)
        {
            return;
        }

        _listedOwnDatabase = databases.FirstOrDefault(database => database.IsDefault)?.Name ?? _listedOwnDatabase;
        var current = CurrentDatabase;
        var menu = new MenuFlyout();
        foreach (var system in new[] { false, true })
        {
            var group = databases.Where(database => database.IsSystem == system).ToList();
            if (group.Count > 0 && menu.Items.Count > 0)
            {
                menu.Items.Add(new MenuFlyoutSeparator());
            }

            foreach (var database in group)
            {
                var item = new RadioMenuFlyoutItem
                {
                    Text = database.Name,
                    GroupName = "Databases",
                    IsChecked = database.Name == current,
                };
                var name = database.Name;
                item.Click += (_, _) => PickDatabase(session, name);
                menu.Items.Add(item);
            }
        }

        if (menu.Items.Count == 0)
        {
            menu.Items.Add(new MenuFlyoutItem { Text = Strings.Get("DatabaseNoneListed"), IsEnabled = false });
        }

        AddDatabaseCommands(menu, session, databases);
        menu.ShowAt(DatabaseButton, new FlyoutShowOptions { Placement = FlyoutPlacementMode.BottomEdgeAlignedLeft });
    }

    // New database at the foot of the list, as macOS has it, and a drop of any but the engine's own and this one.
    private void AddDatabaseCommands(MenuFlyout menu, DatabaseSession session, IReadOnlyList<SchemaEntry> databases)
    {
        var abilities = Abilities;
        var droppable = abilities.DropDatabase
            ? databases.Where(database => !database.IsSystem && Droppable(session, database.Name)).ToList()
            : [];
        if (!abilities.CreateDatabase && droppable.Count == 0)
        {
            return;
        }

        menu.Items.Add(new MenuFlyoutSeparator());
        if (abilities.CreateDatabase)
        {
            menu.Items.Add(ObjectMenuItem(
                abilities.Keyspaces ? "ObjectMenuNewKeyspace" : "ObjectMenuNewDatabase",
                Symbol.Add,
                async () => await NewDatabaseAsync().ConfigureAwait(true)));
        }

        if (droppable.Count > 0)
        {
            var drop = new MenuFlyoutSubItem
            {
                Text = Strings.Get(abilities.Keyspaces ? "DatabaseMenuDropKeyspace" : "DatabaseMenuDropDatabase"),
                Icon = new SymbolIcon(Symbol.Delete),
            };
            foreach (var database in droppable)
            {
                var name = database.Name;
                var item = new MenuFlyoutItem { Text = name };
                item.Click += async (_, _) => await DropDatabaseAsync(name).ConfigureAwait(true);
                drop.Items.Add(item);
            }

            menu.Items.Add(drop);
        }
    }

    // Where each database holds schemas of its own, another one is another session, opened beside this one.
    private void PickDatabase(DatabaseSession session, string name)
    {
        if (!ReferenceEquals(_session, session) || name == CurrentDatabase)
        {
            return;
        }

        if (session.Layout == DatabaseLayout.WithSchemas)
        {
            DatabaseRequested?.Invoke(this, name);
            return;
        }

        _defaultDatabase = name == (session.Database ?? _listedOwnDatabase) ? null : name;
        ShowDatabase();
        RevealSchema(name);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // The tree lists each database as a schema, so the pick opens that schema's row and brings it into view.
    private void RevealSchema(string name)
    {
        if (ObjectFilter.Text.Length > 0)
        {
            ObjectFilter.Text = string.Empty;
        }

        ShowTree();
        var node = Objects.FirstOrDefault(each => each.Kind == ObjectNodeKind.Schema && each.Schema == name);
        if (node is null)
        {
            return;
        }

        ObjectTree.SelectedItem = node;
        if (ObjectTree.ContainerFromItem(node) is TreeViewItem row)
        {
            row.IsExpanded = true;
            row.StartBringIntoView();
        }
    }

    private async void OnTabCloseRequested(TabView sender, TabViewTabCloseRequestedEventArgs args) =>
        await CloseTabAsync(args.Tab).ConfigureAwait(true);

    // The window asks again when it is activated, as another program may have changed the file meanwhile.
    public Task CheckFileAsync() => ActiveTab is QueryTabView query ? query.CheckDiskAsync() : Task.CompletedTask;

    private void OnTabSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        ActiveTab?.FocusContent();
        _ = CheckFileAsync();
        UpdateElsewhereBar();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnCancelConnect(object sender, RoutedEventArgs e) => _connection.CancelConnect();

    private async void OnRetry(object sender, RoutedEventArgs e) =>
        await _connection.ConnectAsync(byPerson: true).ConfigureAwait(true);

    private void OnEditConnection(object sender, RoutedEventArgs e) => EditRequested?.Invoke(this, EventArgs.Empty);

    private void OnCopyDetails(object sender, RoutedEventArgs e) => CopyText(_failureDetails);

    // The header a rename swapped for its box, and what the strip allowed before it.
    private sealed class TabRename(
        TabViewItem item, QueryTabView tab, TextBox box, HorizontalAlignment alignment, bool reorders)
    {
        public TabViewItem Item { get; } = item;

        public QueryTabView Tab { get; } = tab;

        public TextBox Box { get; } = box;

        public HorizontalAlignment Alignment { get; } = alignment;

        public bool Reorders { get; } = reorders;

        public string OpenedWith { get; } = box.Text;

        public bool Edited { get; set; }

        // Enter or Escape pressed in the box, which its release then acts on.
        public VirtualKey? Pressed { get; set; }
    }
}
