using System.Collections.ObjectModel;
using System.Globalization;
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
using TablePro.Graphics;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// The closing and reopening of tabs is WorkspaceTabs'; the tree, the bars and the strip's moves are drawn here.
public sealed partial class WorkspaceView : UserControl
{
    private readonly Workbench _workbench;
    private readonly OpenConnection _connection;
    private TabManager _tabManager = null!;
    private TabViewItem? _lastSelectedTab;
    private bool _restoringTab;
    private SessionShare<DatabaseSession>? _share;
    private DatabaseSession? _session;
    private Control? _focusBeforeHold;
    private readonly HashSet<object> _editingHolders = [];

    // What each query tab's text read at its document's version, since the session is written every few seconds.
    private readonly Dictionary<ITabContent, (long Version, LineEnding Ending, SessionTab Tab)> _snapshots = [];
    private WindowId _tearOutWindow;

    // Whether each editor held text at its last change, so Save query... follows the shown one going blank or not.
    private readonly Dictionary<SqlEditor, bool> _editorHasText = [];
    private string? _cueColor;

    internal WorkspaceView(Workbench workbench, OpenConnection connection)
    {
        _workbench = workbench;
        _connection = connection;
        _pending.Changed += OnPendingChanged;
        InitializeComponent();
        AttachControls();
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
            _tabManager.UpdateIconColors(ActualTheme, ConnectionColorBrush);
        };
        ApplyPaneWidth();
        Loaded += (_, _) =>
        {
            UpdateTearOut();
            _workbench.HistoryCleared -= OnHistoryRecorded;
            _workbench.HistoryCleared += OnHistoryRecorded;
            _workbench.HistoryPulled -= OnHistoryPulled;
            _workbench.HistoryPulled += OnHistoryPulled;
            _workbench.ScopeChanged -= OnScopeChanged;
            _workbench.ScopeChanged += OnScopeChanged;
            _workbench.SavedQueriesChanged -= OnSavedQueriesChanged;
            _workbench.SavedQueriesChanged += OnSavedQueriesChanged;
            _workbench.SettingsChanged -= OnSettingsChanged;
            _workbench.SettingsChanged += OnSettingsChanged;
            // A clear, an import or a scope change while another page showed reached no handler here, so the panes
            // read again; the every-connection list reads once, in the scope as it is now.
            if (SidePane.ListsEveryConnection)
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
            _workbench.HistoryPulled -= OnHistoryPulled;
            _workbench.ScopeChanged -= OnScopeChanged;
            _workbench.SavedQueriesChanged -= OnSavedQueriesChanged;
            _workbench.SettingsChanged -= OnSettingsChanged;
        };
    }

    internal void BindTabs(TabView sharedTabs)
    {
        _tabManager = new TabManager(sharedTabs, this);
        _tabManager.Emptied += (_, _) => Emptied?.Invoke(this, EventArgs.Empty);
        _tabManager.CommandsChanged += (_, _) =>
        {
            ShowElsewhere();
            CommandsChanged?.Invoke(this, EventArgs.Empty);
        };
        _tabManager.SessionChanged += (_, _) => SessionChanged?.Invoke(this, EventArgs.Empty);
        _tabManager.TabAttaching += OnTabAttaching;
        _tabManager.TabDetaching += OnTabDetaching;
        _tabManager.ContextMenuRequested += (item, point) =>
            ShowTabContextMenu(item, point);
        _tabManager.RenameFinished += (_, _) => TransfersChanged();
        _tabManager.ClosingChanged += (_, _) => TransfersChanged();
        _tabManager.ConfirmCloseHeldRequested = ConfirmCloseHeldAsync;
    }

    public event EventHandler? EditRequested;

    internal event EventHandler? FileAccessRequested;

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

    internal string ConnectionTitle => _connection.Title;

    public int TabCount => _tabManager.Count;

    public bool CanMoveActiveTab => _tabManager.SelectedItem is { } item && CanMove(item);

    public bool IsConnected => _session is not null;

    public bool HasOpenTransaction => _tabManager.TabItems.Any(item =>
        _tabManager.ContentOf(item) is { } content && WorkspaceNotices.Holds(content.Transaction));

    public bool CanSwitchDatabase => _session is { Layout: not DatabaseLayout.OneDatabase };

    internal bool HasTabs => _tabManager.Count > 0;

    public bool CanReopenTab => _session is not null && _tabManager.ClosedCount > 0;

    internal void ShowActiveTabContent()
    {
        if (_tabManager.SelectedItem is { } item && _tabManager.ContentOf(item) is UIElement view)
        {
            // Setting the child it already has takes the view out of the window and puts it back.
            if (!ReferenceEquals(TabContentHost.Child, view))
            {
                TabContentHost.Child = view;
            }
        }
        else
        {
            TabContentHost.Child = null;
        }

        FollowActiveTab();
    }

    // A tab moved here can show another server's rows than the tree lists.
    private void FollowActiveTab() =>
        Sidebar.Follow(ActiveTab is IPaneContent pane && ReferenceEquals(pane.Share, _share) ? ShownObject.InTree(pane) : null);

    // The tab this connection shows when it next comes to the front.
    internal void RememberTab(TabViewItem item) => _lastSelectedTab = item;

    internal void RememberSelectedTab()
    {
        if (_tabManager.SelectedItem is { } item)
        {
            RememberTab(item);
        }
    }

    internal void RestoreSelectedTab()
    {
        if (_tabManager.SelectedItem is null)
        {
            var item = _lastSelectedTab is not null && _tabManager.TabItems.Contains(_lastSelectedTab)
                ? _lastSelectedTab
                : _tabManager.TabItems.FirstOrDefault();
            if (item is not null)
            {
                // Coming back to a connection from the rail leaves the keyboard on the rail.
                _restoringTab = true;
                try
                {
                    _tabManager.SelectedItem = item;
                }
                finally
                {
                    _restoringTab = false;
                }
            }
        }

        ShowActiveTabContent();
    }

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
        !_activity.IsBusy
        && _session is not null
        && ActiveTab is { IsRunning: false } tab
        && ResultsOf(tab)?.ShownSet is { IsFinished: true };

    // A result still arriving would be shared as if it were all of it.
    public bool CanShareResult => _session is not null && ShareSubjectOf(ActiveTab, ShareKind.Result) is not null;

    // Read on every command update, so the editor's text is read only when the share starts.
    public bool CanShareQuery => _session is not null && ActiveTab is QueryTabView;

    internal ITabContent? ActiveTab => _tabManager.ActiveContent;

    // The connection's colour behind the tab strip, the cue the title bar and the menu bar carry too.
    public void ShowCue(string? color)
    {
        _cueColor = color;
    }

    internal CredentialDialogs CredentialPrompter => new CredentialDialogs(this);

    internal async Task<SecretAnswer?> AskSecretAsync(
        SecretKind kind, PromptReason reason, AuthMode mode, CancellationToken cancellationToken)
    {
        PromptPurpose purpose = kind switch
        {
            SecretKind.SshPassword => new PromptPurpose.SshPassword(reason),
            SecretKind.SshPassphrase => new PromptPurpose.SshPassphrase(string.Empty, reason),
            _ when mode == AuthMode.EntraToken => new PromptPurpose.AccessToken(reason),
            _ => new PromptPurpose.DatabasePassword(reason),
        };
        var answer = await CredentialPrompter.PromptAsync(new CredentialPrompt(
            purpose, _connection.Name, [new PromptField(string.Empty, true)], _connection.TeamRow is null), cancellationToken)
            .ConfigureAwait(true);
        return answer is { Values.Count: 1 } ? new SecretAnswer(answer.Values[0], answer.Remember) : null;
    }

    internal Task<SecretAnswer?> AskFileKeyAsync(PromptPurpose.FileKey question, CancellationToken cancellationToken) =>
        CredentialPrompter.AskFileKeyAsync(
            question, _connection.Name, offerSave: _connection.ConnectionId is not null, cancellationToken);

    // A workspace a tab is moved into starts with none, and reads its tree once the tab is there (Start).
    internal void ShowConnected(SessionShare<DatabaseSession> share, SessionConnection? restore, bool adopted = false)
    {
        _share = share;
        _session = share.Session;
        Host?.OpenSessionsChanged();
        _database.Connect(share.Session.Layout, share.Session.Database);
        if (restore is not null && !adopted)
        {
            _database.Restore(restore.DefaultDatabase);
        }

        Status.Hide();
        ObjectsSplit.Visibility = Visibility.Visible;
        SidePane.SetSession(share.Session);
        Sidebar.SetSession(share.Session);
        if (adopted)
        {
            UpdateTearOut();
            CommandsChanged?.Invoke(this, EventArgs.Empty);
            return;
        }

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
        if (_tabManager.Count > 0)
        {
            _tabManager.SelectedIndex = Math.Clamp(selected, 0, _tabManager.Count - 1);
        }
        else
        {
            NewQueryTab();
        }

        Start();
        Notices.ShowWarnings(share.Session.Warnings);
        if (HistoryVisible)
        {
            _ = SidePane.ShowHistoryAsync(focus: false);
        }
        else if (SavedQueriesVisible)
        {
            _ = SidePane.ShowSavedQueriesAsync(focus: false);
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
        Notices.Watch(session);
        await Sidebar.LoadAsync().ConfigureAwait(true);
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

        var tabs = _tabManager.TabItems
            .Select(item => _tabManager.ContentOf(item))
            .OfType<ITabContent>()
            .Select(content => withWork ? content.WithPendingWork(SnapshotOf(content)) : SnapshotOf(content))
            .ToList();
        return origin with
        {
            Tabs = tabs,
            SelectedTab = ShownTabIndex,
            DefaultDatabase = _database.Default,
        };
    }

    // Only the front connection's tab is selected in the strip the connections share.
    private int ShownTabIndex => _tabManager.SelectedIndex is >= 0 and var selected
        ? selected
        : Math.Max(0, _lastSelectedTab is { } last ? _tabManager.IndexOf(last) : 0);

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
    // A save of the pending changes that runs now is not asked about again, or the question would never end.
    internal bool HasUnconfirmed(ISet<IWorkspaceTab> confirmed) => _tabManager.HasUnconfirmed(confirmed) || CanChangePending;

    // Truncate and Drop waiting for Save are unsaved too, so sign-out and restart ask about them.
    internal PendingWork Pending()
    {
        var tabs = _tabManager.Pending();
        return HasPendingChanges ? tabs with { UnsavedChanges = true } : tabs;
    }

    internal IReadOnlyList<IWorkspaceTab> RunningQueries() => _tabManager.RunningQueries();

    internal bool IsBusy => _tabManager.AnyRunning;

    internal void KeepClosed(IReadOnlyList<SessionTab> tabs)
    {
        _tabManager.KeepClosed(tabs);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    // Without Save when the connection is being made read only.
    // The tabs first, then Truncate and Drop waiting for Save, which Don't save drops so a second ask finds none.
    internal async Task<bool> ConfirmCloseAsync(ISet<IWorkspaceTab> confirmed, bool offerSave = true) =>
        await _tabManager.ConfirmCloseAsync(confirmed, offerSave).ConfigureAwait(true)
        && await ConfirmPendingAsync(offerSave).ConfigureAwait(true);

    public async Task CloseTabsAsync(bool keepClosed = false)
    {
        Notices.Stop();
        // A pending individual close must not create a replacement while disconnect is awaiting it.
        _share = null;
        _session = null;
        Host?.OpenSessionsChanged();
        SidePane.SetSession(null);
        Sidebar.EndSession();
        _database.Disconnect();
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
        _activity.Cancel();
        _tabManager.FinishRename(commit: false, focus: false);
        _tabManager.Leave();
        await _tabManager.CloseAllAsync(keepClosed).ConfigureAwait(true);
        _tabManager.ClearAll();
        UpdateTearOut();
        _snapshots.Clear();
        ObjectsSplit.Visibility = Visibility.Collapsed;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // Also how SQL from elsewhere opens in an editor: a definition's text or a run from the history.
    public void NewQueryTab(string? sql = null, string? title = null) =>
        AddQuery(sql, title ?? NextQueryTitle(), null, _database.Default);

    // A definition read from another database runs there; rolledBack says the app ended in the tab's transaction.
    private TabViewItem? AddQuery(
        string? sql,
        string title,
        int? index,
        string? database = null,
        string? filePath = null,
        bool rolledBack = false,
        SessionTab? restored = null,
        SqlFileRead? onDisk = null,
        TeamQueryOrigin? teamQuery = null,
        bool stopsAtError = false)
    {
        if (_share is null)
        {
            return null;
        }

        return AddTab(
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
                restored?.WrapText,
                teamQuery ?? restored?.TeamQuery,
                stopsAtError || restored?.StopsAtError == true),
            Symbol.Document,
            index);
    }

    // The tab in front stays there.
    private TabViewItem? OpenLooseTab(string sql, string title)
    {
        var front = _tabManager.SelectedItem;
        var added = AddQuery(sql, title, null, _database.Default);
        _tabManager.SelectedItem = front;
        return added;
    }

    private void CloseLooseTab(object tab)
    {
        if (tab is TabViewItem item)
        {
            _ = _tabManager.DiscardAsync(item);
        }
    }

    private bool WriteSession() => Host?.WriteSessionNow() == true;

    private bool ShowShared(QueryTabView query) => Host?.ShowShared(query) == true;

    // The tab here that edits that one's query together.
    internal TabViewItem? SharedTab(QueryTabView query) => _tabManager.TabItems.FirstOrDefault(item =>
        _tabManager.ContentOf(item) is QueryTabView view && view.Shares(query));

    internal void BringForward(TabViewItem item)
    {
        UncoverTabs();
        _tabManager.SelectedItem = item;
    }

    // The tab that edits the query already comes forward, with what the team changed meanwhile.
    private void OpenTeamQuery(TeamQuery query)
    {
        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is QueryTabView view && view.Edits(query))
            {
                _tabManager.SelectedItem = item;
                view.FollowTeamQuery();
                return;
            }
        }

        AddQuery(query.Sql, query.Name, null, _database.Default, teamQuery: TeamQueryOrigin.Of(query));
    }

    // The tab that has the file already comes forward; false when the workspace has no connection to open it on.
    public async Task<bool> OpenSqlFileAsync(string path)
    {
        ArgumentNullException.ThrowIfNull(path);
        if (_share is null)
        {
            return false;
        }

        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is QueryTabView { FilePath: { } open } && string.Equals(
                    Path.GetFullPath(open), Path.GetFullPath(path), StringComparison.OrdinalIgnoreCase))
            {
                _tabManager.SelectedItem = item;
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
                DefaultButton = ContentDialogButton.Close,
            };
            await WindowDialogs.ShowAsync(dialog, this).ConfigureAwait(true);
            return true;
        }

        if (_share is null)
        {
            return false;
        }

        AddQuery(read.Text, Path.GetFileName(path), null, _database.Default, path, onDisk: read);
        FileUsed?.Invoke(this, path);
        return true;
    }

    // Per connection and the database it is in, as macOS keys a table's filter.
    private ITableFilters TableFilters =>
        _workbench.TableFilters.For(() => FilterConnection, _session?.Database);

    private string FilterConnection => _connection.TeamRow is { } row
        ? TableFilterMemory.ConnectionKey(row)
        : TableFilterMemory.ConnectionKey(_connection.ConnectionId, _connection.Origin.FilePath);

    // The open tab of the table is brought forward rather than a second one opened.
    private TableTabView? OpenTable(ObjectEntry entry)
    {
        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is TableTabView view && view.Shows(entry.Schema, entry.Name))
            {
                _tabManager.SelectedItem = item;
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
            _workbench.ColumnLayouts.For(() => FilterConnection, _session?.Database),
            _workbench.HighlightRules.For(() => FilterConnection, _session?.Database),
            _workbench.FilterPresets.For(() => FilterConnection, _session?.Database),
            _workbench.ReferenceLabels.For(() => FilterConnection, _session?.Database));
        AddTab(table, ObjectNode.IconOf(kind), index);
        return table;
    }

    private void AddNewTable(string? schema, int? index)
    {
        if (_share is null)
        {
            return;
        }

        var view = new NewTableTabView(_share, TabContext, schema);
        AddTab(view, ObjectNode.IconOf(ObjectKind.Table), index);
        view.Load();
    }

    // The created table takes the new table tab's place, on its Structure, once the tree lists it.
    private async void OnTableCreated(object? sender, TableName table)
    {
        if (_tabManager.FindByContent(sender!) is not { } item)
        {
            return;
        }

        await RefreshAsync().ConfigureAwait(true);
        var index = _tabManager.IndexOf(item);
        if (index < 0 || !ReferenceEquals(_tabManager.ContentOf(item), sender))
        {
            return;
        }

        if (AddTable(table.Schema, table.Name, ObjectKind.Table, index + 1, null) is not { } created)
        {
            return;
        }

        created.ShowStructure();
        await _tabManager.DiscardAsync(item).ConfigureAwait(true);
        if (_tabManager.FindByContent(created) is { } shown)
        {
            _tabManager.SelectedItem = shown;
        }
    }

    private async void OnTableCreatedOnClose(object? sender, EventArgs e) => await RefreshAsync().ConfigureAwait(true);

    private void OpenDefinition(ObjectEntry entry)
    {
        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is DefinitionTabView view && view.Shows(entry))
            {
                _tabManager.SelectedItem = item;
                return;
            }
        }

        AddDefinition(entry, null);
    }

    private void OpenKey(ObjectEntry entry)
    {
        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is KeyTabView view && view.Shows(entry.Name))
            {
                _tabManager.SelectedItem = item;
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
        AddTab(view, ObjectNode.IconOf(ObjectKind.Key), index);
        view.Load();
    }

    private void AddDefinition(ObjectEntry entry, int? index)
    {
        if (_share is null)
        {
            return;
        }

        var definition = new DefinitionTabView(_share, TabContext, entry);
        AddTab(definition, ObjectNode.IconOf(entry.Kind), index);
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
            case { Kind: TabKind.Diagram }:
                AddDiagram(tab.Schema, tab.DiagramPlaces, index);
                break;
            case { Kind: TabKind.Compare }:
                AddCompare(index);
                break;
            case { Kind: TabKind.Terminal }:
                // A terminal's program ended with the tab, so a reconnect does not start another.
                break;
            default:
                AddQuery(tab.Sql, tab.Title, index, tab.Database, tab.FilePath, tab.HeldTransaction, tab);
                break;
        }
    }

    // A copy on its own connection: a file stays with the tab that has it open, and edits and transactions stay behind.
    // A tab moved here can still run on the session it came from, whose server an edited connection may have left.
    internal bool CanDuplicate(TabViewItem item) =>
        !EditingHeld
        && _tabManager.ContentOf(item) is IPaneContent { Share: { } share } content
        && ReferenceEquals(share, _share)
        // Until its page is read, a table's page and order are of two reads.
        && content is not TableTabView { IsRunning: true }
        && content is QueryTabView or TableTabView or DefinitionTabView or KeyTabView or DiagramTabView;

    internal void DuplicateTab(TabViewItem item)
    {
        if (!CanDuplicate(item) || _tabManager.ContentOf(item) is not { } content)
        {
            return;
        }

        // A page is the same rows only in the same order and at the same size.
        var tab = SessionTabs.Copy(SnapshotOf(content));
        if (content is TableTabView table)
        {
            tab = tab with { Sort = table.Model.ShownSort, PageSize = table.Model.Page.Size };
        }

        if (tab.Kind == TabKind.Query)
        {
            tab = tab with { Title = QueryTitles.Next(TakenQueryTitles(), Strings.Get("QueryTabTitle")) };
        }

        Restore(tab, _tabManager.IndexOf(item) + 1);
    }

    public void CloseActiveTab()
    {
        if (_tabManager.SelectedItem is { } item)
        {
            _ = _tabManager.CloseAsync(item);
        }
    }

    internal void CloseTab(TabViewItem item) => _ = _tabManager.CloseAsync(item);

    public void ReopenClosedTab()
    {
        if (_share is null || _tabManager.TakeClosed() is not { } closed)
        {
            return;
        }

        // A new tab may have taken the closed one's number meanwhile, as the lowest free one.
        var tab = QueryTitles.Reopened(closed.Tab, TakenQueryTitles(), Strings.Get("QueryTabTitle"));
        Restore(tab, Math.Min(closed.Index, _tabManager.Count));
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

    // False when nothing was kept. Name is what the dialog starts with, else the text's first line.
    private async Task<bool> SaveQueryAsync(string sql, string? name = null)
    {
        sql = sql.Trim();
        if (_connection.ConnectionId is not { } connectionId || sql.Length == 0)
        {
            return false;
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
            return false;
        }

        if (await SaveQueryDialog.SaveAsync(this, store, connectionId, _connection.Name, sql, name).ConfigureAwait(true)
            is not { } place)
        {
            return false;
        }

        await SidePane.RevealAsync(place).ConfigureAwait(true);
        return true;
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
            || !ReferenceEquals(_share, share)
            || _activity.TryBegin() is not { } run)
        {
            return;
        }

        // Read now, since the dialogs left the tab free to run again or page meanwhile.
        using var exporting = run;
        var name = Path.GetFileName(request.Path);
        Task<long> export;
        long? total = null;
        // Reported on this thread, so the bar counts the rows written as they go.
        var progress = new Progress<long>(rows => Activity.ShowRows(name, rows, total));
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
            Activity.ShowEnded(InfoBarSeverity.Error, Strings.Get("ExportRowsGone"));
            return;
        }

        Activity.ShowRunning(Strings.Format("ExportRunning", name));
        try
        {
            var written = await export.ConfigureAwait(true);
            Activity.ShowEnded(InfoBarSeverity.Success, Strings.Plural("ExportDone", written, written, name));
        }
        catch (OperationCanceledException)
        {
            Activity.ShowEnded(InfoBarSeverity.Informational, Strings.Get("ExportCancelled"));
        }
        catch (TableProException exception)
        {
            Activity.ShowEnded(InfoBarSeverity.Error, Strings.Error(exception.Error));
        }
        catch (ObjectDisposedException)
        {
            // A new run or a close let go of the rows as the export began.
            Activity.ShowEnded(InfoBarSeverity.Error, Strings.Get("ExportRowsGone"));
        }
    }

    private Task ImportCsvAsync(ObjectEntry entry) => ImportIntoTableAsync(
        entry,
        (session, table, onRows, token) => ImportCsvDialog.RunAsync(this, session, table, onRows, token),
        "ImportCsvRunning");

    private Task ImportXlsxAsync(ObjectEntry entry) => ImportIntoTableAsync(
        entry,
        (session, table, onRows, token) => ImportXlsxDialog.RunAsync(this, session, table, onRows, token),
        "ImportXlsxRunning");

    // One at a time with exports, so the bar and its Stop button belong to it while the rows go in.
    private async Task ImportIntoTableAsync(
        ObjectEntry entry,
        Func<DatabaseSession, TableName, Action<long>, CancellationToken, Task<CsvImportResult?>> runDialog,
        string runningKey)
    {
        if (_session is not { } session || _activity.TryBegin() is not { } run)
        {
            return;
        }

        var table = new TableName(entry.Schema, entry.Name);
        using var importing = run;
        try
        {
            var result = await runDialog(
                    session,
                    table,
                    rows => Activity.ShowRunning(Strings.Format(runningKey, rows, entry.Name)),
                    importing.Token)
                .ConfigureAwait(true);
            if (result is null)
            {
                Activity.Close();
                return;
            }

            Activity.ShowEnded(result.Succeeded ? InfoBarSeverity.Success : InfoBarSeverity.Error, result.Message);
            if (result.TableChanged)
            {
                // Taken before the first refresh, since a tab can open, close or move while one runs.
                var views = _tabManager.TabItems
                    .Select(item => _tabManager.ContentOf(item))
                    .OfType<TableTabView>()
                    .Where(view => view.Shows(entry.Schema, entry.Name))
                    .ToList();
                foreach (var view in views)
                {
                    if (_tabManager.FindByContent(view) is not null)
                    {
                        await view.RefreshRowsAsync().ConfigureAwait(true);
                    }
                }
            }
        }
        finally
        {
            importing.Dispose();
        }
    }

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
        foreach (var item in _tabManager.TabItems.ToList())
        {
            if (_tabManager.ContentOf(item) is TableTabView view && view.Model.ShowsReference(reference))
            {
                view.ShowData();
                _tabManager.SelectedItem = item;
                return;
            }

            if (ReferenceEquals(_tabManager.ContentOf(item), sender))
            {
                index = _tabManager.IndexOf(item) + 1;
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

    public async Task RefreshAsync()
    {
        if (_session is null)
        {
            return;
        }

        // The tree does not wait for the answer about a table's unsaved changes.
        var tree = Sidebar.RefreshAsync();
        if (ActiveTab is TableTabView table)
        {
            await table.RefreshShownAsync().ConfigureAwait(true);
        }

        await tree.ConfigureAwait(true);
    }

    // Vim's :q closes the tab it was typed in; the tab commands select as VimCommandLine.TargetTab reads them.
    private void OnTabCommandRequested(object? sender, VimExCommand command)
    {
        if (command is VimExCommand.CloseTab)
        {
            var typedIn = _tabManager.FindByContent(sender!);
            if (typedIn is not null)
            {
                _ = _tabManager.CloseAsync(typedIn);
            }
        }
        else if (VimCommandLine.TargetTab(command, _tabManager.SelectedIndex, _tabManager.Count) is { } target)
        {
            _tabManager.SelectedIndex = target;
        }
    }

    private bool SelectTab(int position)
    {
        var count = _tabManager.Count;
        if (count == 0)
        {
            return false;
        }

        var index = position == 9 ? count - 1 : position - 1;
        if (index >= count)
        {
            return false;
        }

        _tabManager.SelectedIndex = index;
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
            .SelectMany(workspace => workspace._tabManager.TabItems.Select(item => workspace._tabManager.ContentOf(item)))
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

    private TabViewItem AddTab(ITabContent content, Symbol icon, int? index = null)
    {
        var source = new SymbolIconSource { Symbol = icon };
        if (content is IPaneContent pane && ConnectionColorBrush(pane) is { } brush)
        {
            source.Foreground = brush;
        }

        return _tabManager.AddTab(content, source, index);
    }

    private SolidColorBrush? ConnectionColorBrush(IPaneContent pane) =>
        EngineIcons.Brush(ActualTheme, pane.ConnectionColor);

    internal static WorkspaceView? HolderOf(TabViewItem tab) => TabManager.HolderOf(tab);

    internal void Take(TabViewItem item, ITabContent content, int? index = null) => _tabManager.Take(item, content, index);

    internal ITabContent? ContentOf(TabViewItem item) => _tabManager.ContentOf(item);

    internal int IndexOf(TabViewItem item) => _tabManager.IndexOf(item);

    internal void Release(TabViewItem item) => _tabManager.Release(item);

    private void OnTabAttaching(TabViewItem item)
    {
        ApplyHold(_tabManager.ContentOf(item) as Control);
        if (_tabManager.ContentOf(item) is { } content)
        {
            content.StateChanged += OnSnapshotInvalidated;
            if (content.Editor is { } editor)
            {
                editor.TextChanged += OnEditorHasTextChanged;
                editor.FoldsChanged += OnEditorFoldsInvalidated;
                _editorHasText[editor] = HasText(editor.Document);
            }
        }

        if (_tabManager.ContentOf(item) is TableTabView table)
        {
            table.DialogOwner = this;
            table.ReferenceRequested += OnReferenceRequested;
            table.DraftChanged += OnDraftChanged;
            table.SessionWriteRequested += OnSessionWriteRequested;
            table.AutoRefreshChanged += OnAutoRefreshChanged;
        }

        if (_tabManager.ContentOf(item) is NewTableTabView newTable)
        {
            newTable.DialogOwner = this;
            newTable.Created += OnTableCreated;
            newTable.CreatedOnClose += OnTableCreatedOnClose;
        }

        if (_tabManager.ContentOf(item) is IShareSource source)
        {
            source.ShareRequested += OnShareRequested;
        }

        if (_tabManager.ContentOf(item) is IExportSource exports)
        {
            exports.ExportRequested += OnExportRequested;
        }

        if (_tabManager.ContentOf(item) is IFileAccessSource confined)
        {
            confined.FileAccessRequested += OnFileAccessRequested;
        }

        if (_tabManager.ContentOf(item) is QueryTabView query)
        {
            query.DialogOwner = this;
            query.HistoryRecorded += OnHistoryRecorded;
            query.CanSaveQuery = CanShowSavedQueries;
            query.KeepsQuery = SaveQueryAsync;
            query.OpensLooseTab = OpenLooseTab;
            query.ClosesLooseTab = CloseLooseTab;
            query.WritesSession = WriteSession;
            query.ShowsShared = ShowShared;
            query.FollowTeamQuery();
            query.SaveQueryRequested += OnSaveQueryRequested;
            query.OpenFilesRequested += OnOpenFilesRequested;
            query.FileSaved += OnFileSaved;
            query.RunEnded += OnRunEnded;
            query.CatalogChanged += OnCatalogChanged;
            query.TabCount = () => _tabManager.Count;
            query.TabCommandRequested += OnTabCommandRequested;
            AttachAssistant(query);
        }
        else if (_tabManager.ContentOf(item) is DefinitionTabView definition)
        {
            definition.OpenInEditorRequested += OnOpenInEditor;
        }
        else if (_tabManager.ContentOf(item) is TerminalTabView terminal)
        {
            terminal.NotificationSent += OnTerminalNotification;
        }
        else if (_tabManager.ContentOf(item) is CompareTabView compare)
        {
            compare.Sources = CompareSources;
            compare.OpenInEditorRequested += OnCompareScript;
        }
        else if (_tabManager.ContentOf(item) is DiagramTabView diagram)
        {
            diagram.OpenTableRequested += OnDiagramOpenTable;
            diagram.ShowStructureRequested += OnDiagramShowStructure;
        }
    }

    private void OnTabDetaching(TabViewItem item, bool closed)
    {
        var view = _tabManager.ContentOf(item);

        if (view is ITabContent content)
        {
            content.StateChanged -= OnSnapshotInvalidated;
            if (content.Editor is { } editor)
            {
                editor.TextChanged -= OnEditorHasTextChanged;
                editor.FoldsChanged -= OnEditorFoldsInvalidated;
                _editorHasText.Remove(editor);
            }

            _snapshots.Remove(content);
        }

        if (view is IShareSource source)
        {
            source.ShareRequested -= OnShareRequested;
        }

        if (view is IExportSource exports)
        {
            exports.ExportRequested -= OnExportRequested;
        }

        if (view is IFileAccessSource confined)
        {
            confined.FileAccessRequested -= OnFileAccessRequested;
        }

        if (view is NewTableTabView newTable)
        {
            newTable.Created -= OnTableCreated;
            newTable.CreatedOnClose -= OnTableCreatedOnClose;
        }

        if (view is TableTabView tableTab)
        {
            tableTab.ReferenceRequested -= OnReferenceRequested;
            tableTab.DraftChanged -= OnDraftChanged;
            tableTab.SessionWriteRequested -= OnSessionWriteRequested;
            tableTab.AutoRefreshChanged -= OnAutoRefreshChanged;
        }

        if (view is QueryTabView query)
        {
            query.HistoryRecorded -= OnHistoryRecorded;
            query.SaveQueryRequested -= OnSaveQueryRequested;
            query.OpenFilesRequested -= OnOpenFilesRequested;
            query.FileSaved -= OnFileSaved;
            query.RunEnded -= OnRunEnded;
            query.CatalogChanged -= OnCatalogChanged;
            query.TabCount = static () => 0;
            query.TabCommandRequested -= OnTabCommandRequested;
            query.KeepsQuery = null;
            query.OpensLooseTab = null;
            query.ClosesLooseTab = null;
            query.WritesSession = null;
            query.ShowsShared = null;
            DetachAssistant(query);
        }
        else if (view is DefinitionTabView definition)
        {
            definition.OpenInEditorRequested -= OnOpenInEditor;
        }
        else if (view is TerminalTabView terminal)
        {
            terminal.NotificationSent -= OnTerminalNotification;
        }
        else if (view is CompareTabView compare)
        {
            compare.Sources = static () => [];
            compare.OpenInEditorRequested -= OnCompareScript;
        }
        else if (view is DiagramTabView diagram)
        {
            diagram.OpenTableRequested -= OnDiagramOpenTable;
            diagram.ShowStructureRequested -= OnDiagramShowStructure;
        }

        // TabManager raises this before the tab leaves the strip; native tear-out cannot drop back into an empty primary strip.
        if (_session is not null && _tabManager.Count == 1 && Host is { IsPrimary: true })
        {
            NewQueryTab(title: NextQueryTitle(view as QueryTabView));
        }
    }

    private void OnDraftChanged(object? sender, EventArgs e) => _tabManager.NoteContentChanged(sender);

    public void MoveActiveTabToNewWindow()
    {
        if (CanMoveActiveTab && _tabManager.SelectedItem is { } item)
        {
            Host?.MoveToNewWindow(item);
        }
    }

    // Before the workspace leaves its window, while TabView can still reach the window to unmark its strip.
    public void Leave() => _tabManager.Leave();

    internal void TabStripLayoutUpdated() => _tabManager?.OnLayoutUpdated();

    internal void UpdateTearOut() => _tabManager?.UpdateTearOut();

    internal bool GivesUpTabs =>
        _session is not null && !EditingHeld && !_tabManager.IsRenaming && !_tabManager.IsClosing;

    // A tab may leave a window that keeps another, or the window with the rail.
    private bool CanMove(TabViewItem item) =>
        GivesUpTabs
        && Host is { CanMoveTabs: true }
        && _tabManager.ContentOf(item) is not null
        && (Host is { IsPrimary: true } || TabCount > 1);

    private void TransfersChanged()
    {
        UpdateTearOut();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    internal bool EditingHeld => _editingHolders.Count > 0;

    // An edit to a tab already answered for would be lost unasked; what stops a save that runs stays on.
    internal void HoldEditing(object holder, bool held)
    {
        var wasHeld = EditingHeld;
        _ = held ? _editingHolders.Add(holder) : _editingHolders.Remove(holder);
        if (wasHeld == EditingHeld)
        {
            return;
        }

        var focused = !wasHeld && IsLoaded ? FocusManager.GetFocusedElement(XamlRoot) as Control : _focusBeforeHold;
        foreach (var content in _tabManager.TabItems.Select(_tabManager.ContentOf))
        {
            ApplyHold(content as Control);
        }

        SidePane.SetHeld(EditingHeld);
        ShowPendingAnswers();
        UpdateTearOut();
        _focusBeforeHold = EditingHeld ? focused : null;
        if (!EditingHeld && focused is not null)
        {
            _ = RefocusAsync(focused);
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    // A cancelled question's dialog gives the focus back as its closing transition ends, so this waits for that.
    private async Task RefocusAsync(Control focused)
    {
        await WindowDialogs.WhenFreeAsync().ConfigureAwait(true);
        if (!EditingHeld)
        {
            _ = focused.Focus(FocusState.Programmatic);
        }
    }

    private void ApplyHold(Control? content)
    {
        if (content is not null)
        {
            content.IsEnabled = !EditingHeld;
        }
    }

    // A tab moved back keeps the session it came with, and a closing one stays in the strip after it let go of its own.
    internal IReadOnlyList<DatabaseSession> Sessions =>
        [.. _tabManager.TabItems.Select(_tabManager.ContentOf).OfType<IPaneContent>()
            .Select(content => content.Share)
            .Where(share => share is { Holders: > 0 })
            .Select(share => share?.Session)
            .Append(_session)
            .OfType<DatabaseSession>()
            .Distinct()];

    private void OnOpenFilesRequested(object? sender, IReadOnlyList<string> paths) =>
        OpenFilesRequested?.Invoke(this, paths);

    private void OnFileSaved(object? sender, string path) => FileUsed?.Invoke(this, path);

    private void OnSnapshotInvalidated(object? sender, EventArgs e)
    {
        if (sender is ITabContent content)
        {
            _snapshots.Remove(content);
        }
    }

    private void OnEditorFoldsInvalidated(object? sender, EventArgs e)
    {
        if (_snapshots.Keys.FirstOrDefault(content => ReferenceEquals(content.Editor, sender)) is { } content)
        {
            _snapshots.Remove(content);
        }
    }

    private void OnEditorHasTextChanged(object? sender, EventArgs e)
    {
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

    private void OnAutoRefreshChanged(object? sender, EventArgs e) => CommandsChanged?.Invoke(this, EventArgs.Empty);

    // The strip is shared, so the tab can be another connection's, whose workspace asks before it closes the tab.
    internal bool ShowTabContextMenu(Windows.Graphics.PointInt32 screenPoint)
    {
        if (_tabManager.TabAt(screenPoint, out _) is not { } item || HolderOf(item) is not { } holder)
        {
            return false;
        }

        var local = XamlRoot.CoordinateConverter.ConvertScreenToLocal(screenPoint);
        var point = XamlRoot.Content.TransformToVisual(item).TransformPoint(local);
        holder.ShowTabContextMenu(item, point);
        return true;
    }

    internal void TabPressed(Windows.Graphics.PointInt32 screenPoint) => _tabManager.TabPressed(screenPoint);

    internal bool RenameTabAt(Windows.Graphics.PointInt32 screenPoint) => _tabManager.RenameTabAt(screenPoint);

    private void ShowTabContextMenu(TabViewItem item, Windows.Foundation.Point? position) =>
        _tabManager.ShowContextMenuFor(
            item,
            position,
            CanMove,
            tab => Host?.MoveToNewWindow(tab),
            tab => _tabManager.CloseAsync(tab));

    // A tab keeps the connection it was opened on, so it joins only a workspace of that connection.
    private bool Accepts(TabViewItem tab) =>
        HolderOf(tab) is { } source
        && _connection.IsSame(source._connection.Origin)
        && !(source.Host is { IsPrimary: true } && source.TabCount == 1)
        && !(source._tabManager.ContentOf(tab) is ProcessesTabView && ProcessesItem is { } open && !ReferenceEquals(open, tab));

    internal void TearOutWindowRequested(TabViewTabTearOutWindowRequestedEventArgs args)
    {
        if (Host is { } host)
        {
            _tearOutWindow = host.TearOutWindow(_connection);
            args.NewWindowId = _tearOutWindow;
        }
    }

    internal void TearOutRequested(TabViewItem tab)
    {
        Host?.TearOut(tab, _tearOutWindow);
    }

    internal bool AcceptsTornTabs(IEnumerable<TabViewItem> tabs) =>
        Host is { AcceptsTabs: true } && tabs.All(Accepts);

    internal void ReceiveTornTabs(IEnumerable<TabViewItem> tabs, int index)
    {
        foreach (var tab in tabs)
        {
            if (HolderOf(tab) is not { } source)
            {
                continue;
            }

            var content = source.ContentOf(tab);
            if (content is null)
            {
                continue;
            }

            _tearOutWindow = source.XamlRoot.ContentIslandEnvironment.AppWindowId;
            source.Release(tab);
            Take(tab, content, index++);
        }

        // A tab keeps the session it came with, which can hold its file another way than this window's does.
        if (!ShowsChangesOnConnect
            && _session is { } own
            && FileHold.Of(own) is { } hold
            && Sessions.Select(FileHold.Of).Any(other => other is not null && !other.IsAs(hold)))
        {
            ShowChangesOnConnect(asksBeforeWrites: false);
        }
    }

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

    // Where each database holds schemas of its own, another one is another session, opened beside this one.
    private void PickDatabase(DatabaseSession session, string name)
    {
        if (!ReferenceEquals(_session, session) || name == _database.Current)
        {
            return;
        }

        if (session.Layout == DatabaseLayout.WithSchemas)
        {
            DatabaseRequested?.Invoke(this, name);
            return;
        }

        _database.Pick(name);
        Sidebar.ShowDatabase();
        Sidebar.RevealSchema(name);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // The window asks again when it is activated, as another program may have changed the file meanwhile.
    public Task CheckFileAsync() => ActiveTab is QueryTabView query ? query.CheckDiskAsync() : Task.CompletedTask;

    // The window's strip selected one of this workspace's tabs.
    internal void ActiveTabSelected()
    {
        RememberSelectedTab();
        ShowActiveTabContent();
        if (!_restoringTab)
        {
            // The focus goes to the tab, which a pane over it would leave out of sight.
            UncoverTabs();
            FocusActiveTab();
        }

        _ = CheckFileAsync();
        ShowElsewhere();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // A tab just put in the host that cannot take the focus yet takes it once loaded.
    private void FocusActiveTab()
    {
        if (ActiveTab is not { } tab)
        {
            return;
        }

        tab.FocusContent();
        if (tab is not FrameworkElement { IsLoaded: false } view || HoldsFocus(view))
        {
            return;
        }

        void OnLoaded(object sender, RoutedEventArgs args)
        {
            view.Loaded -= OnLoaded;
            // The tab's menu closes when the focus leaves it, so a menu opened before the tab loaded keeps it.
            if (_tabManager.OpenMenu is { } menu)
            {
                menu.Closed += (_, _) => FocusTab();
            }
            else
            {
                FocusTab();
            }
        }

        void FocusTab()
        {
            if (ReferenceEquals(ActiveTab, tab))
            {
                tab.FocusContent();
            }
        }

        view.Loaded += OnLoaded;
    }

    private bool HoldsFocus(DependencyObject view)
    {
        var element = XamlRoot is { } root ? FocusManager.GetFocusedElement(root) as DependencyObject : null;
        for (; element is not null; element = VisualTreeHelper.GetParent(element))
        {
            if (ReferenceEquals(element, view))
            {
                return true;
            }
        }

        return false;
    }

    private void OnFileAccessRequested(object? sender, EventArgs e) => FileAccessRequested?.Invoke(this, EventArgs.Empty);
}
