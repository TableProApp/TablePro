using Microsoft.UI;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.ConnectionForm;
using TablePro.App.Model;
using TablePro.App.Model.QuickSwitcher;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Editor.Model;
using TablePro.Interop;
using Windows.Graphics;
using Windows.System;

namespace TablePro.App;

// The primary window holds the rail; a tab window holds one connection's tabs moved out of it, and hands the
// shell's own commands (the Connections page, Settings, the connection form) back to the primary.
public sealed partial class MainWindow : Window, IShell, IWorkspaceHost
{
    // A change is on disk this long after it, however fast the typing goes on.
    private static readonly TimeSpan SaveDelay = TimeSpan.FromSeconds(2);

    // A session file another program holds is tried again, each time later, until this far apart.
    private static readonly TimeSpan LongestRetry = TimeSpan.FromSeconds(30);

    // A server that does not answer holds the exit only this long; the process ends what is left.
    private static readonly TimeSpan CloseLimit = TimeSpan.FromSeconds(5);

    // The title bar's width below which Support TablePro would crowd the tags and the caption buttons.
    private const double SupportButtonMinimumWidth = 1000;

    private readonly Workbench _workbench;
    private readonly MainWindow _primary;
    private readonly HomeView? _home;
    private readonly List<OpenConnection> _open = [];

    // .sql files opened while no connection was connected, which the next workspace to connect opens.
    private readonly List<string> _waitingFiles = [];
    private readonly Dictionary<string, ConnectionFormWindow> _forms = [];
    private readonly List<MainWindow> _tabWindows = [];
    // Native AOT trims OverlappedPresenter's wrapper, so AppWindow.Presenter reads back as its base type.
    private readonly OverlappedPresenter _presenter = OverlappedPresenter.Create();
    private readonly bool _restoreMaximized;
    private readonly IReadOnlyList<TabWindowState> _restoreWindows = [];

    // The primary's alone: it writes the session for every window.
    private readonly SessionWriter? _saves;
    private readonly Microsoft.UI.Dispatching.DispatcherQueueTimer? _saveTimer;
    private readonly SessionEnd? _sessionEnd;
    private TimeSpan _nextRetry = SaveDelay;
    private SettingsView? _settings;
    private KeyboardShortcutsView? _keyboard;
    private AccountKeysView? _keys;
    private TeamKeysView? _teamKeys;
    private SyncApprovalsView? _approvalsPage;
    private OpenConnection? _front;

    // The connection whose cue the title bar shows, painted again when the theme changes.
    private OpenConnection? _cue;

    // The setup guide while it is the page in front; leaving it by any route ends it (core 0057).
    private SetupView? _setup;
    private bool _launchGateAsked;
    private bool _choosingRail;
    private EffectiveKeymap? _keysShown;
    private readonly List<KeyboardAccelerator> _submenuKeys = [];

    // The command palette while it is open, its per-connection frecency, and the commands and connections a committed
    // row routes to, filled each time it opens.
    private CommandPalette? _palette;
    private PaletteFrecencyStore? _frecency;
    private IReadOnlyDictionary<string, Action> _paletteCommands = new Dictionary<string, Action>(StringComparer.Ordinal);
    private IReadOnlyList<SavedConnection> _paletteConnections = [];

    // A tab window that has not taken a tab yet, kept hidden for the next drag out of a strip.
    private MainWindow? _spare;
    private bool _isSpare;
    private bool _closing;
    private bool _checkingClose;

    internal MainWindow(Workbench workbench)
    {
        _workbench = workbench;
        _primary = this;
        InitializeComponent();
        Prepare();
        Title = Strings.Get("AppDisplayName");
        _saves = new SessionWriter(workbench.Sessions);
        _saveTimer = DispatcherQueue.CreateTimer();
        _saveTimer.Interval = SaveDelay;
        _saveTimer.IsRepeating = false;
        _saveTimer.Tick += async (timer, _) =>
        {
            timer.Stop();
            timer.Interval = SaveDelay;
            await SaveSessionInBackgroundAsync();
        };
        var sessionEnd = new SessionEnd(this, OnSessionEnding, ShutdownBlockReason, OnSessionHeld);
        _sessionEnd = sessionEnd;
        Closed += (_, _) => sessionEnd.Dispose();

        // Where the window stood last time, whether or not its connections come back.
        var session = workbench.Sessions.Load();
        if (session.Window is { } placement && WindowInterop.Restore(this, placement))
        {
            _restoreMaximized = placement.Maximized;
        }

        workbench.ObjectPaneWidth = session.ObjectPaneWidth ?? ObjectPane.DefaultWidth;
        workbench.LoadRecentFiles(session.RecentFiles);
        _home = new HomeView(workbench, this);
        _home.LibraryRead += OnLibraryRead;
        _home.SetupGuideRequested += (_, _) => ShowSetupGuide();
        Rail.Content = _home;
        Rail.SelectedItem = HomeItem;
        Closed += (_, _) => _home.WindowClosed();
        UpdateRail();
        // What the app ended holding without a close comes back even with Reopen at startup off.
        var reopened = workbench.Settings.ReopenSession ? session : session.Recovered();
        Restore(reopened);
        _restoreWindows = reopened.TabWindows;
        _ = RefreshMarksAsync();
    }

    private MainWindow(
        Workbench workbench, MainWindow primary, OpenConnection connection, WindowPlacement? placement, bool spare,
        bool createQuery = true)
    {
        _workbench = workbench;
        _primary = primary;
        _isSpare = spare;
        InitializeComponent();
        Prepare();
        if (placement is not null && WindowInterop.Restore(this, placement))
        {
            _restoreMaximized = placement.Maximized;
        }

        // Shown and hidden again by TabView on every press on a tab (microsoft/microsoft-ui-xaml#10154, #10155).
        if (spare)
        {
            AppWindow.IsShownInSwitchers = false;
            WindowInterop.Cloak(this, true);
        }

        Add(connection);
        Show(connection, createQuery);
    }

    private static readonly string[] SqlSuffixes = [".sql", ".psql", ".pgsql"];

    // Raised once the last session is written, before the connections close, so a new launch may own the data folder.
    internal event EventHandler? SessionSaved;

    public bool IsPrimary => ReferenceEquals(_primary, this);

    // Shut down, with its windows hidden, until the process ends or an update's restart replaces it.
    internal bool IsEnding => _primary._closing;

    public bool CanMoveTabs => !_primary._checkingClose && !_closing;

    public bool AcceptsTabs => !_isSpare && !_primary._checkingClose && AppWindow.IsVisible;

    private WorkspaceView? Workspace => (Rail.Content as WorkspaceView) is { IsConnected: true } view ? view : null;

    private IEnumerable<MainWindow> AllWindows =>
        _spare is null ? [this, .. _tabWindows] : [this, .. _tabWindows, _spare];

    // A maximized window is maximized once shown, over the bounds it restores to.
    public void ActivateRestored()
    {
        Activate();
        if (_restoreMaximized)
        {
            _presenter.Maximize();
        }

        foreach (var saved in _restoreWindows)
        {
            OpenTabWindow(new OpenConnection(_workbench, saved.Connection), saved.Placement).ActivateRestored();
        }
    }

    public void NewConnection()
    {
        if (!IsPrimary)
        {
            _primary.NewConnection();
            return;
        }

        ShowForm(null);
    }

    public void NewConnection(ConnectionDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        if (!IsPrimary)
        {
            _primary.NewConnection(draft);
            return;
        }

        ShowForm(null, draft);
    }

    public void EditConnection(SavedConnection connection)
    {
        ArgumentNullException.ThrowIfNull(connection);
        ShowForm(connection);
    }

    public void Connect(SavedConnection connection)
    {
        ArgumentNullException.ThrowIfNull(connection);
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.Connect(connection);
            return;
        }

        ConnectSaved(connection);
    }

    private OpenConnection ConnectSaved(SavedConnection connection)
    {
        var open = Open(new SessionConnection
        {
            ConnectionId = connection.Id,
            Name = connection.Name,
            EngineId = connection.EngineId,
        });
        open.Mark(connection.EngineId, connection.Color);
        open.SetAiPolicy(connection.AiPolicy ?? AiPolicy.Ask);
        // The tags come from the library's snapshot, which names each one.
        _ = RefreshMarksAsync();
        return open;
    }

    // A team's copy, which this computer never saves: it opens like a file, with no saved connection behind it.
    public void Connect(TeamConnectionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.Connect(row);
            return;
        }

        var open = Open(new SessionConnection
        {
            TeamRow = row.Origin,
            Name = row.Name,
            EngineId = row.Connection.EngineId,
        });
        Mark(open, row);
    }

    // A restored team row and one the team changed take the copy's colour and AI level as the team holds them now.
    private void MarkTeamRows()
    {
        foreach (var open in _open)
        {
            if (open.TeamRow is { } origin && _workbench.TeamLibrary.Connection(origin) is { } row)
            {
                Mark(open, row);
            }
        }
    }

    // A teammate's level never lets the assistant send more than Ask from this computer.
    private static void Mark(OpenConnection open, TeamConnectionRow row)
    {
        open.Mark(row.Connection.EngineId, row.Connection.Color);
        open.SetAiPolicy(row.Connection.AiPolicy == AiPolicy.Never ? AiPolicy.Never : AiPolicy.Ask);
    }

    // A tab window picks too: a .sql file opens on its own connection, a database file in the primary window.
    public async Task OpenFileAsync()
    {
        var picker = new FileOpenPicker(AppWindow.Id) { SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        foreach (var suffix in _workbench.Engines.SelectMany(engine => engine.FileSuffixes).Distinct())
        {
            picker.FileTypeFilter.Add("." + suffix);
        }

        foreach (var suffix in SqlSuffixes)
        {
            picker.FileTypeFilter.Add(suffix);
        }

        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        if (result is not null)
        {
            await OpenAnyFileAsync(result.Path);
        }
    }

    // As macOS's Open File: a .sql file goes to a query tab, any other file opens as a database.
    internal async Task OpenAnyFileAsync(string path)
    {
        if (SqlSuffixes.Contains(Path.GetExtension(path), StringComparer.OrdinalIgnoreCase))
        {
            await OpenSqlFileAsync(path);
        }
        else if (!IsPrimary)
        {
            _primary.Activate();
            _primary.OpenFile(path);
        }
        else
        {
            OpenFile(path);
        }
    }

    // The front connection's workspace takes the file; with none connected, it waits for the next one to connect.
    internal async Task OpenSqlFileAsync(string path)
    {
        if (!IsPrimary && Workspace is not { IsConnected: true })
        {
            _primary.Activate();
            await _primary.OpenSqlFileAsync(path);
            return;
        }

        var target = Rail.Content is WorkspaceView { IsConnected: true } shown
            ? shown
            : _front?.View is { IsConnected: true } front ? front : null;
        if (target is not null)
        {
            if (_front is { } open && ReferenceEquals(open.View, target) && !ReferenceEquals(Rail.Content, target))
            {
                Select(open);
            }

            await target.OpenSqlFileAsync(path);
            return;
        }

        if (!_waitingFiles.Contains(path, StringComparer.OrdinalIgnoreCase))
        {
            _waitingFiles.Add(path);
        }

        ShowHome();
        _home?.ShowMessage(Strings.Format("SqlFileWaits", Path.GetFileName(path)), InfoBarSeverity.Informational);
    }

    private async Task OpenWaitingFilesAsync(OpenConnection open)
    {
        if (_waitingFiles.Count == 0 || !open.View.IsConnected)
        {
            return;
        }

        var files = _waitingFiles.ToList();
        _waitingFiles.Clear();
        foreach (var file in files)
        {
            await open.View.OpenSqlFileAsync(file);
        }
    }

    // session.json keeps the list, so a change is written as any other session change is.
    private void OnRecentFilesChanged(object? sender, EventArgs e)
    {
        ShowRecentFiles();
        if (IsPrimary)
        {
            SessionChanged();
        }
    }

    // Built again when the list changes, in each window's own menu bar.
    private void ShowRecentFiles()
    {
        MenuOpenRecent.Items.Clear();
        foreach (var path in _workbench.RecentFiles.Paths)
        {
            var item = new MenuFlyoutItem { Text = path };
            ToolTipService.SetToolTip(item, path);
            item.Click += async (_, _) =>
            {
                if (File.Exists(path))
                {
                    await OpenSqlFileAsync(path);
                }
                else
                {
                    _workbench.ForgetFile(path);
                }
            };
            MenuOpenRecent.Items.Add(item);
        }

        if (MenuOpenRecent.Items.Count > 0)
        {
            MenuOpenRecent.Items.Add(new MenuFlyoutSeparator());
        }

        var clear = new MenuFlyoutItem
        {
            Text = Strings.Get("MenuClearRecent"),
            IsEnabled = _workbench.RecentFiles.Paths.Count > 0,
        };
        clear.Click += (_, _) => _workbench.ClearRecentFiles();
        MenuOpenRecent.Items.Add(clear);
    }

    // Built again when the projects or the scope change, in each window's own menu bar.
    private void ShowProjects()
    {
        ProjectMenus.Fill(
            MenuProject.Items,
            _workbench,
            "Menu",
            async () => await NewProjectAsync(),
            async () => await ManageProjectsAsync());
        if (_home is not null && ReferenceEquals(Rail.Content, _home))
        {
            Title = ProjectTitle();
        }
    }

    private void OnProjectChanged(object? sender, EventArgs e) => ShowProjects();

    // The item clicked checked itself; the menu goes back to the project the lists show.
    private void OnScopeReadFailed(object? sender, ScopeReadFailedEventArgs e) => ShowProjects();

    private string ProjectTitle()
    {
        var app = Strings.Get("AppDisplayName");
        var project = _workbench.ActiveProjectRecord?.Name;
        return string.IsNullOrEmpty(project) ? app : $"{app} - {project}";
    }

    private async Task NewProjectAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.NewProjectAsync();
            return;
        }

        ShowHome();
        await _home.NewProjectAsync();
    }

    private async Task ManageProjectsAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.ManageProjectsAsync();
            return;
        }

        ShowHome();
        await _home.ManageProjectsAsync();
    }

    public async Task ImportAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.ImportAsync();
            return;
        }

        var picker = new FileOpenPicker(AppWindow.Id);
        picker.FileTypeFilter.Add(".json");
        var result = await picker.PickSingleFileAsync();
        if (result is null)
        {
            return;
        }

        ShowHome();
        try
        {
            var summary = await _workbench.Library.ImportAsync(result.Path, _workbench.ActiveProject);
            _workbench.NotifyLibraryChanged();
            _home.ShowMessage(Strings.Format("ImportDone", summary.Added, summary.Updated), InfoBarSeverity.Success);
            await HandOffAsync(SetupGuide.Handoff(summary.ConnectionIds, ImportSource.FileOrLink));
        }
        catch (TableProException exception)
        {
            _home.ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
        }
    }

    // The outcome lands in the Connections page's bar, as a file import's does.
    public async Task ImportFromAppAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.ImportFromAppAsync();
            return;
        }

        ShowHome();
        if (await ImportFromAppDialog.RunAsync(Root, _workbench) is not { } ending)
        {
            return;
        }

        if (ending.Wrote)
        {
            _workbench.NotifyLibraryChanged();
        }

        if (ending.Outcome is { QueriesAdded: > 0 })
        {
            _workbench.NotifySavedQueriesChanged();
        }

        _home.ShowMessage(ImportFromAppPanel.Describe(ending), ImportFromAppPanel.Severity(ending));
        await HandOffAsync(SetupGuide.Handoff(ending.ConnectionIds, ending.Source));
    }

    // Help > Setup Guide and the Connections page's card open it whatever the library holds (core 0057, G6).
    public void ShowSetupGuide()
    {
        if (_home is null)
        {
            _primary.Activate();
            _primary.ShowSetupGuide();
            return;
        }

        if (_setup is { } shown)
        {
            Show(shown);
            return;
        }

        var importer = new CoreForeignImporter(_workbench.Core, ForeignAppDirs.ForCurrentUser());
        var guide = new SetupGuide(importer);
        var setup = new SetupView(_workbench, this, importer, guide);
        setup.Ended += async (_, ending) => await FinishSetupAsync(setup, ending);
        setup.BackChanged += (_, _) => ShowSetupBack();
        _setup = setup;
        if (Rail.IsPaneVisible)
        {
            // Nothing on the rail stays selected, so Connections leaves the guide as any other item does.
            _choosingRail = true;
            Rail.SelectedItem = null;
            _choosingRail = false;
        }

        Show(setup);
        _ = guide.ProbeAsync(SetupGuide.ProbeLimit);
    }

    // The launch's first read of the library decides whether the guide shows, while the Connections page is in front.
    private async void OnLibraryRead(object? sender, LibrarySnapshot snapshot)
    {
        if (_launchGateAsked)
        {
            return;
        }

        _launchGateAsked = true;
        // A snapshot narrowed to a project counts that project; the guide is for a library with nothing anywhere.
        var connections = snapshot.Connections.Count;
        if (connections == 0 && snapshot.Scope is not null)
        {
            try
            {
                connections = (await _workbench.Library.GetSnapshotAsync().ConfigureAwait(true)).Connections.Count;
            }
            catch (TableProException)
            {
                return;
            }
        }

        var gate = new SetupGate(
            false, true, connections, _workbench.Settings.SetupGuideSeen, LaunchWork: _waitingFiles.Count > 0);
        if (ReferenceEquals(Rail.Content, _home) && SetupGuide.ShouldShow(gate))
        {
            ShowSetupGuide();
        }
    }

    // Finish and Skip: seen first, then the recorded connection, else what the guide's imports wrote.
    private async Task FinishSetupAsync(SetupView setup, SetupEnding ending)
    {
        if (!ReferenceEquals(_setup, setup))
        {
            return;
        }

        _setup = null;
        _workbench.UpdateSettings(settings => settings with { SetupGuideSeen = true });
        setup.Dispose();
        switch (ending)
        {
            case SetupEnding.NewConnection:
                ShowHome();
                NewConnection();
                break;
            case SetupEnding.Sample:
                await OpenSampleAsync();
                break;
            default:
                ShowHome();
                await HandOffAsync(ending);
                break;
        }
    }

    // Open connects, a selection shows checked on the Connections page, none leaves the page as it is.
    private async Task HandOffAsync(SetupEnding ending)
    {
        switch (ending)
        {
            case SetupEnding.Open open:
                try
                {
                    var snapshot = await _workbench.Library.GetSnapshotAsync();
                    if (snapshot.Connections.FirstOrDefault(saved => saved.Id == open.Id) is { } connection)
                    {
                        Connect(connection);
                    }
                }
                catch (TableProException exception)
                {
                    _home?.ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
                }

                break;
            case SetupEnding.SelectInLibrary select:
                _home?.SelectConnections(select.Ids);
                break;
            default:
                break;
        }
    }

    private static void ShowSetupBack()
    {
    }

    public async Task ExportConnectionsAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.ExportConnectionsAsync();
            return;
        }

        ShowHome();
        await _home.ExportConnectionsAsync();
    }

    public async Task OpenSampleAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.OpenSampleAsync();
            return;
        }

        try
        {
            Connect(await _workbench.InstallSampleAsync());
        }
        catch (Exception exception) when (exception is TableProException or IOException or UnauthorizedAccessException)
        {
            ShowHome();
            _home.ShowMessage(Strings.Error(exception), InfoBarSeverity.Error);
        }
    }

    public void ShowSettings()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowSettings();
            return;
        }

        if (Rail.IsPaneVisible)
        {
            Rail.SelectedItem = Rail.SettingsItem;
        }
        else
        {
            Show(Settings());
        }
    }

    // A sub-page of Settings: it leads back there, as Settings leads back to the Connections page.
    public void ShowKeyboardShortcuts()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowKeyboardShortcuts();
            return;
        }

        var page = _keyboard ??= new KeyboardShortcutsView(_workbench);
        page.Refresh();
        Show(page);
    }

    // A sub-page of Settings, as the keyboard shortcuts page is.
    public void ShowAccountKeys()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowAccountKeys();
            return;
        }

        var page = _keys ??= new AccountKeysView(_workbench);
        page.Refresh();
        Show(page);
    }

    // A sub-page of Settings, as the end-to-end encryption page is.
    public void ShowTeamKeys()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowTeamKeys();
            return;
        }

        var page = _teamKeys ??= new TeamKeysView(_workbench);
        page.Refresh();
        Show(page);
    }

    // A sub-page of Settings, as the end-to-end encryption page is; it leads back there once nothing waits.
    public void ShowSyncApprovals()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowSyncApprovals();
            return;
        }

        var page = _approvalsPage ??= new SyncApprovalsView(_workbench, LeaveSyncApprovals);
        page.Refresh();
        Show(page);
    }

    private void LeaveSyncApprovals()
    {
        if (Rail.Content is SyncApprovalsView)
        {
            Show(Settings());
        }
    }

    WindowId IWorkspaceHost.TearOutWindow(OpenConnection connection) => _primary.SpareFor(connection);

    void IWorkspaceHost.TearOut(TabViewItem tab, WindowId window) => _primary.Receive(tab, window);

    void IWorkspaceHost.MoveToNewWindow(TabViewItem tab) => _primary.MoveOut(tab);

    void IWorkspaceHost.WriteSessionNow() => _primary.WriteSessionBeforeSave();

    // The front connection alone would miss the primary strip while another rail item is in front.
    IEnumerable<WorkspaceView> IWorkspaceHost.WorkspacesOf(DatabaseSession session) =>
        _primary.AllWindows
            .SelectMany(window => window._open)
            .Where(open => ReferenceEquals(open.Session, session))
            .Select(open => open.View);

    // No engine lets the core tell SQLite from DuckDB by the file's header.
    internal void OpenFile(string path, string? engineId = null)
    {
        if (!Utf8Text.CanEncode(path))
        {
            ShowHome();
            _home?.ShowMessage(Strings.Format("PathNotText", path), InfoBarSeverity.Error);
            return;
        }

        Open(new SessionConnection { FilePath = path, Name = Path.GetFileName(path), EngineId = engineId ?? string.Empty });
    }

    // Each press on a tab asks for a window before any drag, so one is kept hidden for the same connection.
    private WindowId SpareFor(OpenConnection connection)
    {
        if (_spare is { } spare && spare._front?.Session == connection.Session)
        {
            return spare.AppWindow.Id;
        }

        DropSpare();
        _spare = new MainWindow(_workbench, this, connection.Adopt(), placement: null, spare: true, createQuery: false);
        return _spare.AppWindow.Id;
    }

    private void Receive(TabViewItem tab, WindowId window)
    {
        var target = AllWindows.FirstOrDefault(each => each.AppWindow.Id.Value == window.Value);
        if (target?.Workspace is not { } workspace)
        {
            return;
        }

        var promoted = ReferenceEquals(target, _spare);
        if (promoted)
        {
            _spare = null;
            target.Promote();
            _tabWindows.Add(target);
        }

        var source = WorkspaceView.HolderOf(tab);
        if (source is null || source.ContentOf(tab) is not { } content)
        {
            return;
        }

        source.Release(tab);
        workspace.Take(tab, content);
        if (promoted)
        {
            workspace.Start();
        }
    }

    private void MoveOut(TabViewItem tab)
    {
        if (!CanMoveTabs)
        {
            return;
        }

        var source = WorkspaceView.HolderOf(tab);
        var from = AllWindows.FirstOrDefault(window => window._open.Any(open => open.View == source));
        if (source is null || from?._open.First(open => open.View == source) is not { } connection)
        {
            return;
        }

        var tabContent = source.ContentOf(tab);
        if (tabContent is null)
        {
            return;
        }

        // Cascaded from the window the tab leaves, at the size that window has when restored.
        var placement = WindowInterop.Placement(from) is { } bounds
            ? bounds with
            {
                X = bounds.X + (int)(32 * WindowInterop.Scale(from)),
                Y = bounds.Y + (int)(32 * WindowInterop.Scale(from)),
                Maximized = false,
            }
            : null;
        var window = OpenTabWindow(connection.Adopt(), placement, createQuery: false);
        source.Release(tab);
        window.Workspace?.Take(tab, tabContent);
        window.Workspace?.Start();
        window.Activate();
    }

    private void Prepare()
    {
        var scale = WindowInterop.Scale(this);
        _presenter.PreferredMinimumWidth = (int)(500 * scale);
        _presenter.PreferredMinimumHeight = (int)(480 * scale);
        AppWindow.SetPresenter(_presenter);
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleBarGrid);
        UpdateCaptionPadding();
        EngineIcons.Tint(SupportHeart, "pink");
        TitleBarGrid.SizeChanged += (_, args) =>
        {
            if (args.NewSize.Width != args.PreviousSize.Width)
            {
                ShowTitleBarEnd();
            }
        };
        ShowTitleBarEnd();
        TitleBarTabs.Loaded += (_, _) => CollapseTabContent(TitleBarTabs);
        TitleBarTabs.TabTearOutWindowRequested += OnTitleBarTabTearOutWindowRequested;
        TitleBarTabs.TabTearOutRequested += OnTitleBarTabTearOutRequested;
        TitleBarTabs.ExternalTornOutTabsDropping += OnTitleBarExternalTornOutTabsDropping;
        TitleBarTabs.ExternalTornOutTabsDropped += OnTitleBarExternalTornOutTabsDropped;
        TitleBarTabs.LayoutUpdated += (_, _) => _front?.View.TabStripLayoutUpdated();
        var tabContextMenu = new WindowContextMenu(
            this,
            point => Workspace?.ShowTabContextMenu(point) == true,
            point => Workspace?.TabPressed(point),
            point => Workspace?.RenameTabAt(point) == true);
        Closed += (_, _) => tabContextMenu.Dispose();
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        if (MicaController.IsSupported())
        {
            SystemBackdrop = new MicaBackdrop { Kind = MicaKind.BaseAlt };
        }

        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var width = Math.Min((int)(1280 * scale), area.Width);
        var height = Math.Min((int)(820 * scale), area.Height);
        AppWindow.MoveAndResize(new RectInt32(
            area.X + ((area.Width - width) / 2),
            area.Y + ((area.Height - height) / 2),
            width,
            height));
        Themes.Apply(this, _workbench.Settings.Theme);
        Root.ActualThemeChanged += (_, _) => ShowCue(_cue);
        Root.SizeChanged += (_, args) =>
        {
            Rail.PaneDisplayMode = args.NewSize.Width < 640
                ? NavigationViewPaneDisplayMode.LeftMinimal
                : NavigationViewPaneDisplayMode.LeftCompact;
        };
        // Another program may have changed an open .sql file while the window was in the background.
        Activated += async (_, args) =>
        {
            _primary.NoteActivation(this, args.WindowActivationState != WindowActivationState.Deactivated);
            // Notifications may have been turned on in Windows Settings while this window was in the back.
            if (args.WindowActivationState != WindowActivationState.Deactivated)
            {
                _settings?.ShowNotificationState();
            }

            if (args.WindowActivationState != WindowActivationState.Deactivated && Workspace is { } workspace)
            {
                await workspace.CheckFileAsync();
            }
        };
        ShowKeys();
        ShowRecentFiles();
        ShowProjects();
        WatchUpdates();
        _workbench.RecentFilesChanged += OnRecentFilesChanged;
        _workbench.ProjectChanged += OnProjectChanged;
        _workbench.ScopeChanged += OnProjectChanged;
        _workbench.ScopeReadFailed += OnScopeReadFailed;
        _workbench.SettingsChanged += OnSettingsChanged;
        _workbench.LibraryChanged += OnLibraryChanged;
        Root.KeyDown += OnRootKeyDown;
        Root.GotFocus += OnRootGotFocus;
        _workbench.TeamLibraryChanged += OnTeamLibraryChanged;
        _workbench.TeamLibraryOwners.Discarded += OnTeamLibraryDiscarded;
        _workbench.AccountChanged += OnAccountChanged;
        AppWindow.Closing += OnClosing;
        Closed += OnClosed;
        Closed += (_, _) => _primary.NoteActivation(this, active: false);
    }

    private MainWindow OpenTabWindow(OpenConnection connection, WindowPlacement? placement, bool createQuery = true)
    {
        var window = new MainWindow(_workbench, this, connection, placement, spare: false, createQuery);
        _tabWindows.Add(window);
        return window;
    }

    // The spare took a tab: it now shows as a window of its own.
    private void Promote()
    {
        _isSpare = false;
        WindowInterop.Cloak(this, false);
        AppWindow.IsShownInSwitchers = true;
        if (_front is { } open)
        {
            ShowName(open);
        }
    }

    private void DropSpare()
    {
        if (_spare is { } spare)
        {
            _spare = null;
            spare.CloseForGood();
        }
    }

    private void CloseForGood()
    {
        _closing = true;
        Close();
    }

    private SettingsView Settings() => _settings ??= new SettingsView(_workbench, this);

    private void Restore(SessionState state)
    {
        foreach (var connection in state.Connections)
        {
            Add(connection);
        }

        if (state.Front >= 0 && state.Front < _open.Count)
        {
            Select(_open[state.Front]);
        }
    }

    // The person opened it, so its connect may ask before a team row uses this computer's credentials.
    private OpenConnection Open(SessionConnection origin)
    {
        var open = _open.FirstOrDefault(item => item.IsSame(origin));
        if (open is null)
        {
            open = Add(origin);
            open.ConnectWhenShownByPerson();
        }

        Select(open);
        if (open.State == ConnectionState.Failed)
        {
            _ = open.ConnectAsync(byPerson: true);
        }

        return open;
    }

    // Another database of a server whose databases hold their own schemas opens as its own rail item, as Linux opens
    // it beside the connection; one already open, the connection's own included, is brought forward.
    private OpenConnection? OpenDatabase(OpenConnection from, string database)
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            return _primary.OpenDatabase(from, database);
        }

        if (from.TeamRow is { } row)
        {
            return OpenTeamDatabase(from, row, database);
        }

        if (from.ConnectionId is not { } id)
        {
            return null;
        }

        var own = _open.FirstOrDefault(item => item.Matches(id, null) && item.Database is null);
        if (own is not null && own.View.OwnDatabase == database)
        {
            Select(own);
            return own;
        }

        var open = Open(new SessionConnection
        {
            ConnectionId = id,
            Name = from.Name,
            EngineId = from.Origin.EngineId,
            Database = database,
        });
        open.Mark(from.Origin.EngineId, from.Color);
        open.SetAiPolicy(from.AiPolicy);
        open.SetTags(from.Tags);
        ShowCue(open);
        return open;
    }

    // A team's copy opens in another database as a saved connection does, read from the team at its connect.
    private OpenConnection OpenTeamDatabase(OpenConnection from, SessionTeamRow row, string database)
    {
        var own = _open.FirstOrDefault(item => item.Matches(row) && item.Database is null);
        if (own is not null && own.View.OwnDatabase == database)
        {
            Select(own);
            return own;
        }

        var open = Open(new SessionConnection
        {
            TeamRow = row,
            Name = from.Name,
            EngineId = from.Origin.EngineId,
            Database = database,
        });
        open.Mark(from.Origin.EngineId, from.Color);
        open.SetAiPolicy(from.AiPolicy);
        ShowCue(open);
        return open;
    }

    private async void OnLibraryChanged(object? sender, EventArgs e) => await RefreshMarksAsync();

    private async void OnSettingsChanged(object? sender, EventArgs e)
    {
        Themes.Apply(this, _workbench.Settings.Theme);
        ShowKeys();
        UpdateCommands();
        if (!_workbench.Settings.TerminalEnabled)
        {
            foreach (var open in _open.ToList())
            {
                await open.View.CloseTerminalTabsAsync().ConfigureAwait(true);
            }
        }
    }

    // An accelerator sits on one element, so each window sets its own; every keyed item gets a label, a space for none.
    private void ShowKeys()
    {
        var keymap = DisplaySettings.Keymap;
        if (ReferenceEquals(_keysShown, keymap))
        {
            return;
        }

        _keysShown = keymap;
        foreach (var (item, action) in KeyedItems())
        {
            item.KeyboardAcceleratorTextOverride = DisplaySettings.KeyLabel(action);
        }

        foreach (var (item, action) in AcceleratedItems())
        {
            item.KeyboardAccelerators.Clear();
            foreach (var accelerator in Accelerators(keymap, action))
            {
                item.KeyboardAccelerators.Add(accelerator);
            }
        }

        // A submenu's items are not in the tree until it opens, so the window's content holds their keys and runs them.
        foreach (var accelerator in _submenuKeys)
        {
            Root.KeyboardAccelerators.Remove(accelerator);
        }

        _submenuKeys.Clear();
        Root.KeyboardAcceleratorPlacementMode = KeyboardAcceleratorPlacementMode.Hidden;
        foreach (var (item, action) in SubmenuAcceleratedItems())
        {
            foreach (var accelerator in Accelerators(keymap, action))
            {
                var target = item;
                accelerator.Invoked += (_, args) =>
                {
                    if (target.IsEnabled)
                    {
                        args.Handled = true;
                        PaletteCommands.Run(target);
                    }
                };
                Root.KeyboardAccelerators.Add(accelerator);
                _submenuKeys.Add(accelerator);
            }
        }
    }

    private static IEnumerable<KeyboardAccelerator> Accelerators(EffectiveKeymap keymap, string action)
    {
        foreach (var chord in keymap.KeysOf(action))
        {
            if (EditorKey.VirtualKeyOf(chord.Key) is { } code)
            {
                yield return new KeyboardAccelerator
                {
                    Key = (VirtualKey)code,
                    Modifiers = (chord.Control ? VirtualKeyModifiers.Control : VirtualKeyModifiers.None)
                        | (chord.Alt ? VirtualKeyModifiers.Menu : VirtualKeyModifiers.None)
                        | (chord.Shift ? VirtualKeyModifiers.Shift : VirtualKeyModifiers.None),
                };
            }
        }
    }

    // The menu items whose keys the keymap sets; MenuDocumentation keeps F1, which no preset moves.
    private (MenuFlyoutItem Item, string Action)[] AcceleratedItems() =>
    [
        (MenuNewConnection, "newConnection"),
        (MenuOpenFile, "openFile"),
        (MenuCommandPalette, "quickSwitcher"),
        (MenuNewQueryTab, "newTab"),
        (MenuCloseTab, "closeTab"),
        (MenuReopenTab, "reopenClosedTab"),
        (MenuSaveChanges, "saveChanges"),
        (MenuSaveAs, "saveAs"),
        (MenuDiscardChanges, "discardChanges"),
        (MenuExportResults, "exportResults"),
        (MenuSettings, "showSettings"),
        (MenuAddRow, "addRow"),
        (MenuDuplicateRow, "duplicateRow"),
        (MenuPreviewSql, "previewSQL"),
        (MenuShowConnections, "manageConnections"),
        (MenuShowObjects, "toggleTableBrowser"),
        (MenuFilterObjects, "focusSidebarSearch"),
        (MenuShowHistory, "toggleHistory"),
        (MenuRefresh, "refresh"),
        (MenuSwitchDatabase, "openDatabase"),
        (MenuRun, "executeAllStatements"),
        (MenuRunStatement, "executeQuery"),
        (MenuStop, "cancelQuery"),
        (MenuFilterRows, "toggleFilters"),
        (MenuCopyWithHeaders, "copyWithHeaders"),
    ];

    // Keyed items in a submenu, which the palette leaves out: their text names a format, not the command.
    private (MenuFlyoutItem Item, string Action)[] SubmenuAcceleratedItems() =>
    [
        (MenuCopyAsJson, "copyAsJson"),
    ];

    // The editor, the grid and Windows answer these keys themselves, so their items only name them.
    private (MenuFlyoutItem Item, string Action)[] KeyedItems() =>
    [
        .. AcceleratedItems(),
        .. SubmenuAcceleratedItems(),
        (MenuUndo, "undo"),
        (MenuRedo, "redo"),
        (MenuCut, "cut"),
        (MenuCopy, "copy"),
        (MenuPaste, "paste"),
        (MenuSelectAll, "selectAll"),
        (MenuFind, "find"),
        (MenuReplace, "findAndReplace"),
        (MenuFormatQuery, "formatQuery"),
        (MenuDeleteRows, "delete"),
    ];

    private async Task RefreshMarksAsync()
    {
        if (!_open.Any(open => open.ConnectionId is not null))
        {
            return;
        }

        try
        {
            var snapshot = await _workbench.Library.GetSnapshotAsync();
            foreach (var open in _open)
            {
                if (snapshot.Connections.FirstOrDefault(saved => saved.Id == open.ConnectionId) is { } saved)
                {
                    open.Mark(saved.EngineId, saved.Color);
                    open.SetAiPolicy(saved.AiPolicy ?? AiPolicy.Ask);
                    open.SetTags([.. saved.Tags
                        .Select(id => snapshot.Tags.FirstOrDefault(tag => tag.Id == id))
                        .OfType<ConnectionTag>()]);
                    if (ReferenceEquals(_front, open) && ReferenceEquals(Rail.Content, open.View))
                    {
                        ShowCue(open);
                    }

                    if (saved.Name != open.Name)
                    {
                        open.Rename(saved.Name);
                        SessionChanged();
                        // Off its page the window shows the Connections page's title and no cue; Show names it on return.
                        if (ReferenceEquals(_front, open) && ReferenceEquals(Rail.Content, open.View))
                        {
                            ShowName(open);
                        }
                    }
                }
            }
        }
        catch (TableProException)
        {
            // The marks stay as they were; the Connections page says what the library could not read.
        }
    }

    private OpenConnection Add(SessionConnection origin) => Add(new OpenConnection(_workbench, origin));

    private OpenConnection Add(OpenConnection open)
    {
        open.View.BindTabs(TitleBarTabs);
        open.StateChanged += (_, _) => UpdateCommands();
        open.Cancelled += async (_, _) => await CloseConnectionAsync(open);
        open.View.CommandsChanged += (_, _) => UpdateCommands();
        open.View.SessionChanged += (_, _) => SessionChanged();
        open.View.EditRequested += async (_, _) => await EditAsync(open);
        open.View.FileAccessRequested += async (_, _) => await AllowFileAccessAsync(open);
        open.View.DatabaseRequested += (_, database) => OpenDatabase(open, database);
        open.View.FileUsed += (_, path) => _workbench.UseFile(path);
        open.View.OpenFilesRequested += async (_, paths) =>
        {
            foreach (var path in paths)
            {
                await OpenAnyFileAsync(path);
            }
        };
        open.View.CommandsChanged += async (_, _) => await OpenWaitingFilesAsync(open);
        open.View.CommandsChanged += async (_, _) => await OpenLinkTargetAsync(open);
        open.View.Host = this;
        _open.Add(open);
        SessionChanged();
        if (IsPrimary)
        {
            var index = Rail.MenuItems.IndexOf(RailSeparator) + _open.Count;
            Rail.MenuItems.Insert(index, open.RailItem);
            UpdateRail();
        }
        else
        {
            // Truncate and Drop waiting for Save are asked about first; Cancel keeps the window and its bar open.
            open.View.Emptied += async (_, _) =>
            {
                if (await open.View.ConfirmPendingAsync(offerSave: true))
                {
                    Close();
                }
            };
        }

        return open;
    }

    private void Select(OpenConnection open)
    {
        if (!ReferenceEquals(Rail.SelectedItem, open.RailItem))
        {
            Rail.SelectedItem = open.RailItem;
        }
        else
        {
            Show(open);
        }
    }

    private void Show(OpenConnection open, bool createQuery = true)
    {
        _front?.View.RememberSelectedTab();
        _front = open;
        if (!ReferenceEquals(Rail.SelectedItem, open.RailItem))
        {
            _choosingRail = true;
            Rail.SelectedItem = open.RailItem;
            _choosingRail = false;
        }

        open.View.ApplyPaneWidth();
        SetContent(open.View);
        ShowName(open);
        TitleBarTabs.Visibility = Visibility.Visible;
        TitleBarPlain.Visibility = Visibility.Collapsed;
        TitleBarConnectionName.Text = open.Title;
        open.View.UpdateTearOut();
        open.View.RestoreSelectedTab();
        if (open.State == ConnectionState.NotConnected)
        {
            _ = open.ConnectAsync();
        }
        else if (createQuery && !open.View.HasTabs)
        {
            open.View.NewQueryTab();
        }

        UpdateCommands();
        SessionChanged();
    }

    private void Show(UIElement page)
    {
        SetContent(page);
        Title = ReferenceEquals(page, _home) ? ProjectTitle() : Strings.Get("AppDisplayName");
        TitleBarTabs.Visibility = Visibility.Collapsed;
        TitleBarPlain.Visibility = Visibility.Visible;
        TitleBarAppName.Text = Title;
        ShowCue(null);
        UpdateCommands();
    }

    private void SetContent(UIElement page)
    {
        if (Rail.Content is WorkspaceView shown && !ReferenceEquals(shown, page))
        {
            shown.Leave();
        }

        // Any route away from the guide ends it, with nothing run; closing the window is quitting and writes nothing.
        if (_setup is { } setup && ReferenceEquals(Rail.Content, setup) && !ReferenceEquals(page, setup))
        {
            _setup = null;
            setup.Leave();
            setup.Dispose();
            _workbench.UpdateSettings(settings => settings with { SetupGuideSeen = true });
        }

        Rail.Content = page;
    }

    // A tab window is named for its connection in the taskbar and in Alt+Tab, once it shows.
    private void ShowName(OpenConnection open)
    {
        Title = IsPrimary || _isSpare ? Strings.Get("AppDisplayName") : Strings.Format("TabWindowTitle", open.Title);
        ShowCue(open);
    }

    private void ShowCue(OpenConnection? open)
    {
        _cue = open;
        var theme = Root.ActualTheme;
        var tint = open is null ? null : ConnectionCue.Tint(theme, open.Color);
        ConnectionCue.Paint(TitleBarGrid, tint);
        ConnectionCue.Paint(AppMenuBar, tint);
        EnvironmentHost.Child = open is null ? null : ConnectionCue.Label(open.Tags, theme);
        ShowTitleBarEnd();
    }

    private void UpdateCaptionPadding()
    {
        var scale = WindowInterop.Scale(this);
        var rightInset = AppWindow.TitleBar.RightInset;
        var padding = rightInset > 0 ? rightInset / scale : 138;
        DragRegion.Padding = new Thickness(0, 0, padding, 0);
    }

    private void ShowTitleBarEnd()
    {
        SupportButton.Visibility = _cue is not null
            && TitleBarGrid.ActualWidth >= SupportButtonMinimumWidth
            && SupportPrompt.Shows(_workbench.HasPaid)
            ? Visibility.Visible
            : Visibility.Collapsed;
    }

    private void ShowHome()
    {
        if (_home is null)
        {
            _primary.Activate();
            _primary.ShowHome();
            return;
        }

        if (Rail.IsPaneVisible)
        {
            Rail.SelectedItem = HomeItem;
        }
        else
        {
            Show(_home);
        }
    }

    private void UpdateRail()
    {
        if (_home is null)
        {
            return;
        }

        var visible = _open.Count > 0;
        Rail.IsPaneVisible = visible;
        _home.SetSettingsButtonVisible(!visible);
    }

    // Disconnect asks about held transactions in either window, and about a running query in neither, as Reconnect.
    private async Task CloseConnectionAsync(OpenConnection open)
    {
        if (!IsPrimary)
        {
            await RequestCloseAsync(askAboutRunning: false);
            return;
        }

        var wasShown = false;
        if (!await LetGoAsync(open, keepTabs: false, leaving: () =>
            {
                wasShown = ReferenceEquals(Rail.Content, open.View);
                if (wasShown)
                {
                    open.View.Leave();
                }
            }))
        {
            return;
        }

        _open.Remove(open);
        _linkTargets.Remove(open);
        _drainingLinks.Remove(open);
        Rail.MenuItems.Remove(open.RailItem);
        if (ReferenceEquals(_front, open))
        {
            _front = null;
        }

        SessionChanged();
        UpdateRail();
        if (wasShown)
        {
            ShowHome();
        }
    }

    private async Task EditAsync(OpenConnection open)
    {
        if (open.ConnectionId is not { } id)
        {
            return;
        }

        try
        {
            var snapshot = await _workbench.Library.GetSnapshotAsync();
            if (snapshot.Connections.FirstOrDefault(connection => connection.Id == id) is { } saved)
            {
                ShowForm(saved);
            }
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellAsync(Root, Strings.Get("EditConnectionTitle"), Strings.Error(exception.Error));
        }
    }

    // With no saved connection of the person's to hold the choice, a new one to the file starts with it on.
    private async Task AllowFileAccessAsync(OpenConnection open)
    {
        if (open.ConnectionId is not { } id)
        {
            if (open.Session is { FilePath: { } path } session && _workbench.Engine(session.EngineId) is { } engine)
            {
                ShowForm(null, ConnectionDraft.AllowingFileAccess(path, engine, session.SafeMode), open);
            }

            return;
        }

        SavedConnection saved;
        string? refused = null;
        try
        {
            while (true)
            {
                var snapshot = await _workbench.Library.GetSnapshotAsync();
                if (snapshot.Connections.FirstOrDefault(connection => connection.Id == id) is not { } stored)
                {
                    return;
                }

                // Turned down for the file it still names, so it opens no DuckDB file here and asking again would not end.
                if (stored.Database == refused)
                {
                    await AppLinkDialogs.TellAsync(
                        Root, Strings.Get("AllowFileAccessFailedTitle"), Strings.Get("Error_storage_connection_file_moved"));
                    return;
                }

                if (!await ConfirmFileAccessAsync(stored))
                {
                    return;
                }

                // The person allows one file, so a connection edited to another while the question showed asks again.
                if (await _workbench.Library.AllowFileAccessAsync(id, stored.Database) is { } allowed)
                {
                    saved = allowed;
                    break;
                }

                refused = stored.Database;
            }
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellAsync(
                Root, Strings.Get("AllowFileAccessFailedTitle"), Strings.Error(exception.Error));
            return;
        }

        _workbench.NotifyLibraryChanged();
        _primary.ShowOpenDifferently(saved);
        await ReconnectAsync(open);
    }

    private async Task<bool> ConfirmFileAccessAsync(SavedConnection connection)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = Strings.Get("AllowFileAccessTitle"),
            Content = new TextBlock
            {
                Text = Strings.Format("AllowFileAccessText", connection.Name, connection.Database),
                TextWrapping = TextWrapping.Wrap,
            },
            PrimaryButtonText = Strings.Get("AllowFileAccessConfirm"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, Root) == ContentDialogResult.Primary;
    }

    public void EditTeamConnection(TeamConnectionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.EditTeamConnection(row);
            return;
        }

        _ = EditTeamConnectionAsync(row);
    }

    private void OnTeamLibraryChanged(object? sender, EventArgs e) => MarkTeamRows();

    // The form opens on the copy as the team holds it now, with the passwords the team uses for where it points.
    private async Task EditTeamConnectionAsync(TeamConnectionRow shown)
    {
        var row = _workbench.TeamLibrary.Connection(shown.Origin) ?? shown;
        var key = ConnectionFormWindow.TeamKeys(row);
        if (_forms.TryGetValue(key, out var open))
        {
            open.Activate();
            return;
        }

        var secrets = await _workbench.TeamLibrary.SecretsAsync(row);
        if (_forms.TryGetValue(key, out var opened))
        {
            opened.Activate();
            return;
        }

        var form = new ConnectionFormWindow(_workbench, this, row, secrets);
        _forms[key] = form;
        form.Closed += (_, _) => _forms.Remove(key);
        form.TeamEditCompleted += async (_, result) =>
        {
            if (_home is not null)
            {
                await _home.ShowTeamOutcomeAsync(result.Outcome);
            }
        };
        form.Activate();
    }

    // A draft from a URL goes to the new connection's form, open or not, which then shows what the URL names.
    // One that allows a file access has a form of its own, so it never replaces what the person is typing.
    private void ShowForm(SavedConnection? existing, ConnectionDraft? draft = null, OpenConnection? allowing = null)
    {
        if (!IsPrimary)
        {
            _primary.ShowForm(existing, draft, allowing);
            return;
        }

        var key = allowing is null
            ? ConnectionFormWindow.Keys(existing?.Id)
            : ConnectionFormWindow.FileAccessKeys(allowing.Origin);
        if (_forms.TryGetValue(key, out var shown))
        {
            if (draft is not null && allowing is null)
            {
                shown.ShowDraft(draft);
            }

            shown.Activate();
            return;
        }

        var form = new ConnectionFormWindow(_workbench, this, existing, draft);
        _forms[key] = form;
        form.Closed += (_, _) => _forms.Remove(key);
        form.Completed += async (_, result) => await OnFormCompletedAsync(result, allowing);
        form.Activate();
    }

    private async Task OnFormCompletedAsync(FormResult result, OpenConnection? allowing)
    {
        // The window kept ready for a dragged tab shows what its source showed before the save.
        DropSpare();
        foreach (var each in allowing is null ? [] : OpenedAlone(result.Saved, allowing))
        {
            each.Become(result.Saved);
            SessionChanged();
        }

        // Each database the connection is open in takes the new name, and with Connect each connects again.
        foreach (var each in _open.Where(item => item.Matches(result.Saved.Id, null)))
        {
            each.Rename(result.Saved.Name);
        }

        var open = _open.FirstOrDefault(item => item.Matches(result.Saved.Id, null) && item.Database is null);

        // An edited connection that is open connects again with what was saved, and keeps its tabs.
        var reconnecting = result.Connect && open is { State: ConnectionState.Connected or ConnectionState.Failed }
            ? open
            : null;
        if (result.ChangesConnect)
        {
            RestartConnects(result.Saved);
        }

        var crossed = SetSafeMode(result.Saved);
        if (!result.Connect && crossed.Count == 0)
        {
            // A save alone reconnects nothing, so a session still open another way says so.
            ShowOpenDifferently(result.Saved);
            return;
        }

        if (IsHeldAnotherWay(result.Saved))
        {
            await FollowOneWayAsync(result);
            return;
        }

        crossed.RemoveAll(each =>
            ReferenceEquals(each.Open, reconnecting) || each.Open.State != ConnectionState.Connected);
        await ReconnectCrossedAsync(crossed, result.Saved);
        if (!result.Connect)
        {
            return;
        }

        if (reconnecting is not null)
        {
            if (!await LetGoAsync(reconnecting, offerSave: result.Saved.SafeMode != SafeMode.ReadOnly))
            {
                ShowChangesOnConnect(reconnecting, result.Saved);
                return;
            }
        }

        Connect(result.Saved);
        ShowOpenDifferently(result.Saved);
        await ReconnectDatabasesAsync(result.Saved, [.. crossed.Select(each => each.Open)]);
    }

    // The connection's other databases connect again with what was saved too, each keeping its database and its tabs.
    private async Task ReconnectDatabasesAsync(SavedConnection saved, List<OpenConnection> asked)
    {
        var databases = _open
            .Where(item => item.Matches(saved.Id, null)
                && item.Database is not null
                && !asked.Contains(item)
                && item.State is ConnectionState.Connected or ConnectionState.Failed)
            .ToList();
        foreach (var each in databases)
        {
            if (!await LetGoAsync(each, offerSave: saved.SafeMode != SafeMode.ReadOnly))
            {
                ShowChangesOnConnect(each, saved);
                continue;
            }

            await each.ConnectAsync();
        }

        // A question above brought a database forward; the connection the user connected comes back to the front.
        if (databases.Count > 0
            && _open.FirstOrDefault(item => item.Matches(saved.Id, null) && item.Database is null) is { } own)
        {
            Select(own);
        }
    }

    // DuckDB holds a file open one way for the whole app, with or without access to other files and read only or not.
    private bool OpensOneWay(SavedConnection saved) => _workbench.Engine(saved.EngineId) is { OffersFileAccess: true };

    // Any other change leaves the windows that share the file alone, with their temporary tables and their runs.
    private bool IsHeldAnotherWay(SavedConnection saved) =>
        OpensOneWay(saved) && OpenElsewhere(saved, concerned: _ => false) is not null;

    private async Task FollowOneWayAsync(FormResult result)
    {
        var saved = result.Saved;
        if (!await ReopenTogetherAsync(saved) || !result.Connect)
        {
            return;
        }

        if (_open.FirstOrDefault(item => item.Matches(saved.Id, null) && item.Database is null) is { } own)
        {
            Select(own);
        }
        else
        {
            Connect(saved);
        }
    }

    // Every window lets go of the file before any opens it again, or none does.
    private async Task<bool> ReopenTogetherAsync(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        bool Concerned(OpenConnection open) => open.Matches(saved.Id, null);

        // A question another window still asks, as Save does about its statements, is answered before its tabs can go.
        if (_checkingClose
            || windows.Any(window => window._open.Any(Concerned) && WindowDialogs.IsOpen(window.Content.XamlRoot)))
        {
            ShowChangesOnConnect(saved);
            return false;
        }

        List<OpenConnection> holding;
        _checkingClose = true;
        RefreshTabTransfers();
        try
        {
            DropSpare();
            if (OpenElsewhere(saved, Concerned) is { } other)
            {
                Activate();
                ShowChangesOnConnect(saved);
                await AppLinkDialogs.TellAsync(
                    Root,
                    Strings.Format("DatabaseOpenElsewhereTitle", other.Title),
                    Strings.Format("DatabaseOpenElsewhereText", other.Title));
                return false;
            }

            if (!await ConfirmTabsAsync(windows, [], Concerned, offerSave: saved.SafeMode != SafeMode.ReadOnly))
            {
                ShowChangesOnConnect(saved);
                return false;
            }

            holding = [.. windows
                .SelectMany(window => window._open)
                .Where(open => Concerned(open) && open.State != ConnectionState.NotConnected)];
            foreach (var open in holding)
            {
                await open.DisconnectAsync(keepTabs: true);
            }
        }
        finally
        {
            _checkingClose = false;
            RefreshTabTransfers();
        }

        SessionChanged();
        foreach (var open in holding)
        {
            // A window can close while another connects.
            if (AllWindows.Any(window => !window._closing && window._open.Contains(open)))
            {
                await open.ConnectAsync();
            }
        }

        return true;
    }

    // The workspace file access was asked from becomes the connection saved for it, in each window it is open in.
    private List<OpenConnection> OpenedAlone(SavedConnection saved, OpenConnection allowing)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        var all = windows.SelectMany(window => window._open).ToList();
        if (saved.AllowsFileAccess != true || all.Any(open => open.Matches(saved.Id, null)))
        {
            return [];
        }

        var wanted = FileHold.Of(saved);
        return [.. all.Where(open => open.ConnectionId is null && open.IsSame(allowing.Origin) && RunsOnlyOn(open))];

        // One tab on another file would send its statements to this one once the workspace reconnects.
        bool RunsOnlyOn(OpenConnection open) =>
            HoldsOf(open, saved).ToList() is { Count: > 0 } holds && holds.TrueForAll(wanted.IsOf);
    }

    // A workspace, but for those the caller reconnects, that holds the file open a way the connection does not.
    private OpenConnection? OpenElsewhere(SavedConnection saved, Func<OpenConnection, bool> concerned)
    {
        var wanted = FileHold.Of(saved);
        List<MainWindow> windows = [this, .. _tabWindows];
        return windows.SelectMany(window => window._open)
            .FirstOrDefault(open => !concerned(open) && HoldsOf(open, saved).Any(hold => hold.KeepsOut(wanted)));
    }

    private static IEnumerable<FileHold> HoldsOf(OpenConnection open, SavedConnection saved) =>
        open.View.Sessions
            .Where(session => session.EngineId == saved.EngineId)
            .Select(FileHold.Of)
            .OfType<FileHold>();

    private bool OpensDifferently(OpenConnection open, SavedConnection saved) =>
        OpensOneWay(saved) && HoldsOf(open, saved).Any(hold => !hold.IsAs(FileHold.Of(saved)));

    private void ShowOpenDifferently(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        foreach (var open in windows.SelectMany(window => window._open)
            .Where(open => open.Matches(saved.Id, null) && OpensDifferently(open, saved)))
        {
            ShowChangesOnConnect(open, saved);
        }
    }

    // Reconnecting one window alone would find the file still held the old way by another.
    private async Task<SavedConnection?> SavedToReopenAsync(OpenConnection open)
    {
        if (open.ConnectionId is not { } id)
        {
            return null;
        }

        try
        {
            var saved = (await _workbench.Library.GetSnapshotAsync()).Connections
                .FirstOrDefault(connection => connection.Id == id);
            return saved is not null && IsHeldAnotherWay(saved) ? saved : null;
        }
        catch (TableProException)
        {
            // The connect reads the library again and words what failed.
            return null;
        }
    }

    private void ShowChangesOnConnect(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        foreach (var open in windows.SelectMany(window => window._open)
            .Where(open => open.Session is not null && open.Matches(saved.Id, null)))
        {
            ShowChangesOnConnect(open, saved);
        }
    }

    // The core read the saved connection as each connect under way began, in every window.
    private void RestartConnects(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        var matching = windows.SelectMany(window => window._open).Where(item => item.Matches(saved.Id, null));
        foreach (var each in matching.ToList())
        {
            _ = each.RestartConnectAsync();
        }
    }

    // A saved level reaches every window's open sessions of the connection at once, as on Linux. Read only is set
    // as a connection opens, so the sessions a change crosses it on come back, for a reconnect.
    private List<(MainWindow Window, OpenConnection Open)> SetSafeMode(SavedConnection saved)
    {
        var crossed = new List<(MainWindow Window, OpenConnection Open)>();
        List<MainWindow> windows = [this, .. _tabWindows];
        foreach (var window in windows)
        {
            foreach (var each in window._open.Where(item => item.Matches(saved.Id, null)))
            {
                var kept = each.View.Sessions.Where(session => !session.SetSafeMode(saved.SafeMode)).ToList();
                if (kept.Count == 0)
                {
                    if (!OpensDifferently(each, saved))
                    {
                        each.View.HideChangesOnConnect();
                    }

                    continue;
                }

                // Until a new connection opens read only, every write on this one is asked about.
                if (saved.SafeMode == SafeMode.ReadOnly)
                {
                    foreach (var session in kept)
                    {
                        _ = session.SetSafeMode(SafeMode.ConfirmWrites);
                    }
                }

                crossed.Add((window, each));
            }
        }

        return crossed;
    }

    private static async Task ReconnectCrossedAsync(List<(MainWindow Window, OpenConnection Open)> crossed, SavedConnection saved)
    {
        foreach (var (window, each) in crossed)
        {
            if (each.State != ConnectionState.Connected)
            {
                continue;
            }

            // Pending edits are not written on a connection the user is making read only.
            if (await window.LetGoAsync(each, offerSave: saved.SafeMode != SafeMode.ReadOnly))
            {
                await each.ConnectAsync();
            }
            else
            {
                ShowChangesOnConnect(each, saved);
            }
        }
    }

    private static void ShowChangesOnConnect(OpenConnection open, SavedConnection saved)
    {
        var writable = open.View.Sessions.Where(session => !session.IsReadOnly).ToList();
        open.View.ShowChangesOnConnect(
            saved.SafeMode == SafeMode.ReadOnly
            && writable.Count > 0
            && writable.TrueForAll(session => session.SafeMode == SafeMode.ConfirmWrites));
    }

    // Nothing is edited from the first question until the workspace let go, or the edit would go unasked.
    private async Task<bool> LetGoAsync(
        OpenConnection open, bool offerSave = true, bool keepTabs = true, Action? leaving = null)
    {
        open.View.HoldEditing(open, held: true);
        try
        {
            if (!await ConfirmDisconnectAsync(open, offerSave))
            {
                return false;
            }

            _primary.DropSpare();
            leaving?.Invoke();
            await open.DisconnectAsync(keepTabs);
            return true;
        }
        finally
        {
            open.View.HoldEditing(open, held: false);
        }
    }

    // Disconnecting ends each tab's own connection and its pending edits, so both are asked about first, as closing a
    // tab asks. The connection shows first, since the question names one of its tabs.
    private async Task<bool> ConfirmDisconnectAsync(OpenConnection open, bool offerSave = true)
    {
        var confirmed = new HashSet<IWorkspaceTab>();
        if (!open.View.HasUnconfirmed(confirmed))
        {
            return true;
        }

        Activate();
        if (IsPrimary)
        {
            Select(open);
        }
        else
        {
            Show(open);
        }

        return await open.View.ConfirmCloseAsync(confirmed, offerSave);
    }

    private void OnRailSelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (_home is null || _choosingRail)
        {
            return;
        }

        if (args.IsSettingsSelected)
        {
            Show(Settings());
        }
        else if (args.SelectedItem is NavigationViewItem { Tag: OpenConnection open })
        {
            Show(open);
        }
        else
        {
            Show(_home);
        }
    }

    private void OnTitleBarAddTab(TabView sender, object args)
    {
        if (Workspace is { } workspace)
        {
            workspace.NewQueryTab();
            return;
        }

        if (_front is { } front)
        {
            Select(front);
            front.View.NewQueryTab();
        }
    }

#pragma warning disable CA1822 // XAML event handler
    private void OnTitleBarTabCloseRequested(TabView sender, TabViewTabCloseRequestedEventArgs args)
#pragma warning restore CA1822
    {
        if (args.Tab is TabViewItem item && TabManager.HolderOf(item) is { } workspace)
        {
            workspace.CloseTab(item);
        }
    }

    private void OnTitleBarTabSelectionChanged(object sender, SelectionChangedEventArgs args)
    {
        foreach (var removed in args.RemovedItems.OfType<TabViewItem>()
            .Select(WorkspaceView.HolderOf).OfType<WorkspaceView>().Distinct())
        {
            removed.ShowActiveTabContent();
        }

        if (args.AddedItems.Count == 0)
        {
            Workspace?.ShowActiveTabContent();
            return;
        }

        if (args.AddedItems[0] is TabViewItem item && TabManager.HolderOf(item) is { } workspace)
        {
            var open = _open.FirstOrDefault(o => ReferenceEquals(o.View, workspace));
            if (open is not null && !ReferenceEquals(open, _front))
            {
                Show(open);
            }

            workspace.ActiveTabSelected();
        }
    }

    private void OnTitleBarTabTearOutWindowRequested(TabView sender, TabViewTabTearOutWindowRequestedEventArgs args)
    {
        var source = args.Tabs.OfType<TabViewItem>().Select(WorkspaceView.HolderOf).FirstOrDefault();
        source?.TearOutWindowRequested(args);
    }

    private void OnTitleBarTabTearOutRequested(TabView sender, TabViewTabTearOutRequestedEventArgs args)
    {
        foreach (var tab in args.Tabs.OfType<TabViewItem>())
        {
            WorkspaceView.HolderOf(tab)?.TearOutRequested(tab);
        }
    }

    private void OnTitleBarExternalTornOutTabsDropping(TabView sender, TabViewExternalTornOutTabsDroppingEventArgs args)
    {
        var dragged = args.Tabs.OfType<TabViewItem>().ToList();
        var (target, _) = DropTarget(sender, args.DropIndex, dragged);
        args.AllowDrop = target is not null;
    }

    private void OnTitleBarExternalTornOutTabsDropped(TabView sender, TabViewExternalTornOutTabsDroppedEventArgs args)
    {
        var dragged = args.Tabs.OfType<TabViewItem>().ToList();
        var (target, index) = DropTarget(sender, args.DropIndex, dragged);
        target?.ReceiveTornTabs(dragged, index);
    }

    private (WorkspaceView? Target, int Index) DropTarget(
        TabView strip, int dropIndex, List<TabViewItem> dragged)
    {
        var items = strip.TabItems.OfType<TabViewItem>().ToList();
        if (items.Count == 0 || dragged.Count == 0)
        {
            return (null, 0);
        }

        dropIndex = Math.Clamp(dropIndex, 0, items.Count);
        foreach (var candidate in _open.Select(open => open.View).Distinct())
        {
            if (!candidate.AcceptsTornTabs(dragged))
            {
                continue;
            }

            var own = items.Where(item => ReferenceEquals(TabManager.HolderOf(item), candidate)).ToList();
            if (own.Count == 0)
            {
                continue;
            }

            var first = items.IndexOf(own[0]);
            var last = items.IndexOf(own[^1]);
            if (dropIndex < first || dropIndex > last + 1)
            {
                continue;
            }

            return (candidate, own.Count(item => items.IndexOf(item) < dropIndex));
        }

        return (null, 0);
    }

    private static void CollapseTabContent(TabView tabs)
    {
        for (var i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(tabs); i++)
        {
            var child = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(tabs, i);
            if (child is Border border && border.Name == "TabContentBorder")
            {
                border.Visibility = Visibility.Collapsed;
                return;
            }

            if (child is FrameworkElement fe)
            {
                CollapseTabContentInner(fe);
            }
        }
    }

    private static void CollapseTabContentInner(DependencyObject parent)
    {
        for (var i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(parent, i);
            if (child is Border border && border.Name == "TabContentBorder")
            {
                border.Visibility = Visibility.Collapsed;
                return;
            }

            CollapseTabContentInner(child);
        }
    }

    private void OnClosing(AppWindow sender, AppWindowClosingEventArgs args)
    {
        if (_closing)
        {
            return;
        }

        args.Cancel = true;
        if (!_isSpare)
        {
            DispatcherQueue.TryEnqueue(async () => await RequestCloseAsync());
        }
    }

    // afterShutDown runs once the session is saved and every connection closed, before the primary window closes.
    private async Task RequestCloseAsync(bool askAboutRunning = true, Func<Task>? afterShutDown = null)
    {
        if (_primary._checkingClose || _closing)
        {
            return;
        }

        var windows = IsPrimary ? AllWindows.ToList() : [this];
        if (windows.Any(window => WindowDialogs.IsOpen(window.Content.XamlRoot)))
        {
            return;
        }

        _primary._checkingClose = true;
        RefreshTabTransfers();
        try
        {
            var confirmed = new HashSet<IWorkspaceTab>();
            // Apart from confirmed, so a run that ends during the question and leaves a transaction open is asked about.
            var stopped = new HashSet<IWorkspaceTab>();
            while (true)
            {
                if (!await ConfirmTabsAsync(windows, confirmed))
                {
                    return;
                }

                // A tab whose transaction was confirmed is not asked again: that question says its work goes with it.
                var running = askAboutRunning ? RunningQueries(windows, confirmed, stopped) : [];
                if (running.Count == 0)
                {
                    break;
                }

                if (!await ConfirmStopRunningAsync(running))
                {
                    return;
                }

                stopped.UnionWith(running.Select(each => each.Tab));
            }

            if (IsPrimary)
            {
                await ShutDownAsync(keepFolder: afterShutDown is not null);
                if (afterShutDown is not null)
                {
                    await afterShutDown();
                }
            }
            else
            {
                HandTabsToPrimary();
            }

            CloseForGood();
        }
        finally
        {
            _primary._checkingClose = false;
            RefreshTabTransfers();
        }
    }

    // Held transactions and unsaved changes, tab by tab in every window; a save chosen there runs before the close.
    private static async Task<bool> ConfirmTabsAsync(
        List<MainWindow> windows,
        HashSet<IWorkspaceTab> confirmed,
        Func<OpenConnection, bool>? only = null,
        bool offerSave = true)
    {
        bool Asks(OpenConnection open) => only?.Invoke(open) != false && open.View.HasUnconfirmed(confirmed);

        while (windows.SelectMany(window => window._open).Any(Asks))
        {
            foreach (var window in windows)
            {
                foreach (var open in window._open.Where(Asks).ToList())
                {
                    window.Activate();
                    if (window.IsPrimary)
                    {
                        window.Select(open);
                    }
                    else
                    {
                        window.Show(open);
                    }

                    if (!await open.View.ConfirmCloseAsync(confirmed, offerSave))
                    {
                        return false;
                    }
                }
            }
        }

        return true;
    }

    private static List<(string Connection, IWorkspaceTab Tab)> RunningQueries(
        List<MainWindow> windows, HashSet<IWorkspaceTab> confirmed, HashSet<IWorkspaceTab> stopped) =>
        [.. windows.SelectMany(window => window._open)
            .SelectMany(open => open.View.RunningQueries()
                .Where(tab => !confirmed.Contains(tab) && !stopped.Contains(tab))
                .Select(tab => (Connection: open.Title, Tab: tab)))];

    // One question for every query still running, as the macOS app asks before it quits; Cancel keeps every window.
    private async Task<bool> ConfirmStopRunningAsync(List<(string Connection, IWorkspaceTab Tab)> running)
    {
        Activate();
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock
        {
            Text = Strings.Plural("CloseRunningRollsBack", running.Count, running.Count),
            TextWrapping = TextWrapping.Wrap,
        });
        var tabs = new TextBlock
        {
            Text = string.Join("\n", running.Select(each => Strings.Format("CloseRunningTab", each.Tab.Title, each.Connection))),
            TextWrapping = TextWrapping.Wrap,
        };
        AutomationProperties.SetAutomationId(tabs, "CloseRunningTabs");
        content.Children.Add(tabs);
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = Strings.Plural("CloseRunningTitle", running.Count, running.Count),
            Content = content,
            PrimaryButtonText = Strings.Get("CloseRunningButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, Root) == ContentDialogResult.Primary;
    }

    // A tab window's tabs close with it, so the primary reopens them as it reopens a tab closed there.
    private void HandTabsToPrimary()
    {
        foreach (var open in _open)
        {
            var tabs = open.Snapshot().Tabs;
            if (tabs.Count > 0
                && _primary._open.FirstOrDefault(each => each.IsSame(open.Origin)) is { } home)
            {
                home.View.KeepClosed(tabs);
            }
        }
    }

    private void RefreshTabTransfers()
    {
        foreach (var window in _primary.AllWindows.Where(window => !window._closing))
        {
            foreach (var open in window._open)
            {
                open.View.UpdateTearOut();
                open.View.HoldEditing(_primary, _primary._checkingClose);
            }

            window.UpdateCommands();
        }
    }

    // Window.Close raises no AppWindow.Closing, so Exit runs this itself before it closes the primary.
    // keepFolder holds the data folder past the shutdown, so a launch meanwhile hands over to this ending app.
    private async Task ShutDownAsync(bool keepFolder = false)
    {
        if (_closing)
        {
            return;
        }

        _closing = true;
        _saveTimer?.Stop();
        foreach (var form in _forms.Values.ToList())
        {
            form.Close();
        }

        // Before any tab closes, since a closed tab is no longer in what the session lists; its work was asked about.
        _ = _saves?.Save(SessionSnapshot(withWork: false), last: true);
        _workbench.SaveUnsavedSettings();
        if (!keepFolder)
        {
            SessionSaved?.Invoke(this, EventArgs.Empty);
        }

        DropSpare();
        var windows = AllWindows.ToList();
        foreach (var window in windows)
        {
            window.AppWindow.Hide();
        }

        await CloseConnectionsAsync(windows);
        await CloseSyncAsync();
        foreach (var window in _tabWindows.ToList())
        {
            window.CloseForGood();
        }
    }

    // A pass the quit woke, as the settings save does, may be inside a commit, which the exit would cut (E2E F2).
    private async Task CloseSyncAsync()
    {
        try
        {
            await _workbench.CloseSyncAsync().WaitAsync(CloseLimit).ConfigureAwait(true);
        }
        catch (TimeoutException)
        {
            // The process ends a close still running.
        }
    }

    // Each tab stops its run and closes its own connection, so a server ends them as a disconnect, not a dropped link.
    private static async Task CloseConnectionsAsync(List<MainWindow> windows)
    {
        var closing = windows.SelectMany(window => window._open).Select(open => open.DisconnectAsync()).ToList();
        try
        {
            await Task.WhenAll(closing).WaitAsync(CloseLimit).ConfigureAwait(true);
        }
        catch (TimeoutException)
        {
            // The process ends the connections still closing.
        }
        catch (TableProException)
        {
            // A connection that could not close cleanly ends with the process.
        }
    }

    // In the primary window alone, as the macOS app shows its alert once.
    private void OnTeamLibraryDiscarded(object? sender, IReadOnlyList<UnsentTeamEdit> edits)
    {
        if (!IsPrimary)
        {
            return;
        }

        TeamDiscardedBar.Title = Strings.Get("TeamDiscardedTitle");
        TeamDiscardedBar.Message = Strings.Format(
            "TeamDiscardedMessage",
            Strings.ListAnd([.. edits.Select(TeamText.Unsent)]));
        // Narrator reads an InfoBar when it opens, not when its text changes.
        TeamDiscardedBar.IsOpen = false;
        TeamDiscardedBar.IsOpen = true;
    }

    private void OnClosed(object sender, WindowEventArgs args)
    {
        _workbench.SettingsChanged -= OnSettingsChanged;
        _workbench.LibraryChanged -= OnLibraryChanged;
        _workbench.TeamLibraryChanged -= OnTeamLibraryChanged;
        _workbench.ProjectChanged -= OnProjectChanged;
        _workbench.ScopeChanged -= OnProjectChanged;
        _workbench.ScopeReadFailed -= OnScopeReadFailed;
        _workbench.RecentFilesChanged -= OnRecentFilesChanged;
        _workbench.TeamLibraryOwners.Discarded -= OnTeamLibraryDiscarded;
        _workbench.AccountChanged -= OnAccountChanged;
        if (IsPrimary)
        {
            return;
        }

        _primary._tabWindows.Remove(this);
        if (ReferenceEquals(_primary._spare, this))
        {
            _primary._spare = null;
        }
        else if (_primary._spare is { _front.Session: { } held }
            && _open.Any(open => ReferenceEquals(open.Session, held)))
        {
            // The hidden spare adopted this window's session on a press on one of its tabs, and would keep it open.
            _primary.DropSpare();
        }

        _primary.SessionChanged();
        _primary._sessionEnd?.Update();
        foreach (var open in _open)
        {
            _ = open.DisconnectAsync();
        }
    }

    // A crash, a kill or a lost power then keeps what the tabs held a moment ago, not what the last exit saved.
    private void SessionChanged()
    {
        if (!IsPrimary)
        {
            _primary.SessionChanged();
            return;
        }

        // Started by the first change and not again until it fires, so steady typing still saves every SaveDelay.
        if (!_closing && _saveTimer is { IsRunning: false } timer)
        {
            timer.Start();
        }
    }

    private async Task SaveSessionInBackgroundAsync()
    {
        if (_closing || _saves is null || _saveTimer is null)
        {
            return;
        }

        var saved = await _saves.SaveInBackgroundAsync(SessionSnapshot(withWork: true));
        if (saved == SessionSave.Written)
        {
            _nextRetry = SaveDelay;
            if (!_saveTimer.IsRunning)
            {
                _saveTimer.Interval = SaveDelay;
            }
        }
        else if (saved == SessionSave.Refused && !_closing && !_saveTimer.IsRunning)
        {
            // Without a next change, the text the file refused would live only in memory until the exit.
            _saveTimer.Interval = _nextRetry;
            _nextRetry = TimeSpan.FromTicks(Math.Min(_nextRetry.Ticks * 2, LongestRetry.Ticks));
            _saveTimer.Start();
        }
    }

    // The app ends after an exception nothing caught, so what the tabs hold is written first.
    internal void SaveSessionBeforeCrash()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        try
        {
            _saveTimer?.Stop();
            _ = _saves.Save(SessionSnapshot(withWork: true), last: true);
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
        }
    }

    // Windows may end the process once this returns, and closes no window first.
    private void OnSessionEnding()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        _saveTimer?.Stop();
        _ = _saves.Save(SessionSnapshot(withWork: true), last: true);
        _workbench.SaveUnsavedSettings();
        // Restart Manager asks the app to end itself; at a sign-out the process may be gone before this runs.
        DispatcherQueue.TryEnqueue(async () =>
        {
            await ShutDownAsync();
            CloseForGood();
        });
    }

    // The saving tab's edits go in uncertain, so an end before its answer leaves Save blocked; a failure is logged.
    private void WriteSessionBeforeSave()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        try
        {
            if (_saves.Save(SessionSnapshot(withWork: true)) == SessionSave.Refused)
            {
                CrashLog.Write(new IOException("The session file refused the write made before a table save."));
                SessionChanged();
            }
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
        }
    }

    // A forced Restart Manager close ends the app with no WM_ENDSESSION after a FALSE, so the session is written first.
    private void OnSessionHeld()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        _ = _saves.Save(SessionSnapshot(withWork: true));
        _workbench.SaveUnsavedSettings();
    }

    // A running query does not hold a sign-out: stopping it is the default the shutdown guidance asks for.
    private string? ShutdownBlockReason()
    {
        if (_closing)
        {
            return null;
        }

        var pending = AllWindows
            .SelectMany(window => window._open)
            .Aggregate(PendingWork.None, (all, open) => all.Combine(open.View.Pending()));
        return pending switch
        {
            { UnsavedChanges: true, HeldTransaction: true } => Strings.Get("ShutdownBlockedBoth"),
            { UnsavedChanges: true } => Strings.Get("ShutdownBlockedUnsaved"),
            { HeldTransaction: true } => Strings.Get("ShutdownBlockedTransaction"),
            _ => null,
        };
    }

    // withWork keeps the pending edits and held transactions a forced end would lose, for the relaunch to bring back.
    private SessionState SessionSnapshot(bool withWork)
    {
        var connections = _open.Select(open => Persisted(open.Snapshot(withWork))).ToList();
        var front = _front is null ? (connections.Count > 0 ? 0 : -1) : _open.IndexOf(_front);
        var windows = _tabWindows
            .Where(window => window._front is not null)
            .Select(window => new TabWindowState
            {
                Connection = Persisted(window._front!.Snapshot(withWork)),
                Placement = WindowInterop.Placement(window),
            })
            .Where(window => window.Connection.Tabs.Count > 0)
            .ToList();
        return new SessionState
        {
            Connections = connections,
            Front = front,
            Window = WindowInterop.Placement(this),
            ObjectPaneWidth = _workbench.ObjectPaneWidth,
            TabWindows = windows,
            RecentFiles = _workbench.RecentFiles.Paths,
        };
    }

    // Only session.json leaves definition tabs out; a reconnect and a tab window keep them.
    private static SessionConnection Persisted(SessionConnection connection)
    {
        var (tabs, selected) = SessionTabs.Persisted(connection.Tabs, connection.SelectedTab);
        return connection with { Tabs = tabs, SelectedTab = selected };
    }

    private void UpdateCommands()
    {
        // A save the close waits for can still be stopped; nothing else starts until its questions are over.
        var running = Workspace?.ActiveTab;
        var workspace = Workspace is { EditingHeld: false } free ? free : null;
        var tab = workspace?.ActiveTab;
        var front = Rail.Content is WorkspaceView { EditingHeld: false } ? _front : null;
        MenuNewQueryTab.IsEnabled = workspace is not null;
        ShowTerminalCommands(workspace, tab);
        MenuCloseTab.IsEnabled = tab is not null;
        MenuReopenTab.IsEnabled = workspace?.CanReopenTab ?? false;
        MenuMoveTab.IsEnabled = workspace?.CanMoveActiveTab ?? false;
        MenuShowObjects.IsEnabled = workspace is not null;
        MenuShowObjects.IsChecked = workspace?.ObjectsVisible ?? true;
        MenuFilterObjects.IsEnabled = workspace is not null;
        MenuShowHistory.IsEnabled = workspace is not null;
        MenuShowHistory.IsChecked = workspace?.HistoryVisible ?? false;
        MenuShowSavedQueries.IsEnabled = workspace?.CanShowSavedQueries ?? false;
        MenuShowSavedQueries.IsChecked = workspace?.SavedQueriesVisible ?? false;
        MenuShowAssistant.IsEnabled = workspace?.CanShowAssistant ?? false;
        MenuShowAssistant.IsChecked = workspace?.AssistantVisible ?? false;
        MenuWrapText.IsEnabled = tab?.WrapsText is not null;
        MenuWrapText.IsChecked = tab?.WrapsText ?? false;
        var canAsk = workspace?.CanAskAssistant ?? false;
        MenuAiReview.IsEnabled = canAsk;
        MenuAiExplain.IsEnabled = canAsk;
        MenuAiOptimize.IsEnabled = canAsk;
        MenuExplainPlan.IsEnabled = workspace?.CanExplainPlan ?? false;
        MenuSaveQuery.IsEnabled = workspace?.CanSaveQuery ?? false;
        MenuExportResults.IsEnabled = workspace?.CanExport ?? false;
        MenuShareResult.IsEnabled = workspace?.CanShareResult ?? false;
        MenuShareQuery.IsEnabled = workspace?.CanShareQuery ?? false;
        MenuRefresh.IsEnabled = workspace is not null;
        MenuEditConnection.IsEnabled = front?.ConnectionId is not null;
        MenuReconnect.IsEnabled = front is { State: ConnectionState.Connected or ConnectionState.Failed };
        MenuDisconnect.IsEnabled = front is not null;
        // A definition tab reads its text with Reload, not Run, and has nothing to stop.
        MenuRun.IsEnabled = tab is QueryTabView { IsRunning: false } or TableTabView { IsRunning: false };
        MenuRunStatement.IsEnabled = tab is QueryTabView { IsRunning: false };
        MenuFormatQuery.IsEnabled = tab?.Editor is { CanFormat: true };
        MenuStop.IsEnabled = running is QueryTabView { IsRunning: true } or TableTabView { IsRunning: true }
            or KeyTabView { IsRunning: true } or ProcessesTabView { IsRunning: true };
        var editor = tab?.Editor is not null;
        MenuSwitchDatabase.IsEnabled = workspace?.CanSwitchDatabase ?? false;
        MenuNewDatabase.IsEnabled = workspace?.CanCreateDatabase ?? false;
        MenuNewSchema.IsEnabled = workspace?.CanCreateSchema ?? false;
        MenuNewTable.IsEnabled = workspace?.CanCreateTable ?? false;
        MenuExportDatabase.IsEnabled = workspace?.CanExportDatabase ?? false;
        MenuImportSqlFile.IsEnabled = workspace?.CanImportSqlFile ?? false;
        MenuProcesses.IsEnabled = workspace?.CanShowProcesses ?? false;
        MenuERDiagram.IsEnabled = workspace is not null;
        MenuServerSettings.IsEnabled = workspace?.CanShowServerSettings ?? false;
        foreach (var item in new[] { MenuCut, MenuFind, MenuReplace })
        {
            item.IsEnabled = editor;
        }

        var findable = FindableResults(tab) is { CanFind: true };
        MenuFind.IsEnabled = editor || (findable && tab is { GridIsTarget: true });
        MenuHighlightRules.IsEnabled = findable;

        // A table tab has no editor, so its grid's row edits are all Undo and Redo reach there.
        MenuUndo.IsEnabled = editor || tab is { GridIsTarget: true, CanUndoEdit: true };
        MenuRedo.IsEnabled = editor || tab is { GridIsTarget: true, CanRedoEdit: true };
        var rows = tab?.GridRows;
        MenuPaste.IsEnabled = editor || rows is { CanPaste: true };
        MenuCopy.IsEnabled = tab is not null;
        MenuCopyWithHeaders.IsEnabled = tab?.Grid is not null;
        MenuCopyAsCsv.IsEnabled = rows?.CanCopyAs(CopyAs.Csv) == true;
        MenuCopyAsCsvWithHeaders.IsEnabled = rows?.CanCopyAs(CopyAs.CsvWithHeaders) == true;
        MenuCopyAsJson.IsEnabled = rows?.CanCopyAs(CopyAs.Json) == true;
        MenuCopyAsMarkdown.IsEnabled = rows?.CanCopyAs(CopyAs.Markdown) == true;
        MenuCopyAsInsert.IsEnabled = rows?.CanCopyAs(CopyAs.Insert) == true;
        MenuCopyAsInClause.IsEnabled = rows?.CanCopyAs(CopyAs.InClause) == true;
        MenuCopyAs.IsEnabled = rows is not null;
        MenuSelectAll.IsEnabled = tab is not null;
        // A table tab says what its page can do now, a query tab what its result can.
        var table = tab as TableTabView;
        var query = tab as QueryTabView;
        var newTable = tab as NewTableTabView;
        MenuFilterRows.IsEnabled = table is not null;
        // Truncate and Drop waiting for Save take the commands when the tab in front has nothing of its own.
        var pending = workspace is { CanChangePending: true };
        MenuSaveChanges.IsEnabled = table is { CanSave: true } || query is not null || newTable is { CanSave: true }
            || pending;
        MenuSaveAs.IsEnabled = query is not null;
        MenuDiscardChanges.IsEnabled = table is { CanDiscard: true } || query is { CanDiscardRows: true }
            || newTable is { CanDiscard: true } || pending;
        MenuPreviewSql.IsEnabled = table is { CanPreview: true } || query is { CanPreviewRows: true }
            || newTable is { CanPreview: true } || workspace is { HasPendingChanges: true };
        MenuAddRow.IsEnabled = table is { CanAddRow: true } || query is { CanAddRow: true };
        MenuDuplicateRow.IsEnabled = table is { CanChangeRows: true } || query is { CanChangeRows: true };
        MenuDeleteRows.IsEnabled = table is { CanChangeRows: true } || query is { CanChangeRows: true };
        ShowTerminalEditCommands(tab);
        _primary._sessionEnd?.Update();
    }

    private void OnNewConnection(object sender, RoutedEventArgs e) => NewConnection();

    private async void OnOpenFile(object sender, RoutedEventArgs e) => await OpenFileAsync();

    private async void OnImport(object sender, RoutedEventArgs e) => await ImportAsync();

    private async void OnImportFromApp(object sender, RoutedEventArgs e) => await ImportFromAppAsync();

    private async void OnExportConnections(object sender, RoutedEventArgs e) => await ExportConnectionsAsync();

    private void OnNewQueryTab(object sender, RoutedEventArgs e) => Workspace?.NewQueryTab();

    private void OnNewTerminalTab(object sender, RoutedEventArgs e) => Workspace?.NewTerminalTab();

    private async void OnOpenClient(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.OpenClientTerminalAsync().ConfigureAwait(true);
        }
    }

    private async void OnRunFile(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.RunFileAsync().ConfigureAwait(true);
        }
    }

    private async void OnOpenSshShell(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.OpenSshShellAsync().ConfigureAwait(true);
        }
    }

    private void OnCommandPalette(object sender, RoutedEventArgs e) => ShowCommandPalette();

    // Open over this window's Root, toggling off when it is already up, as macOS does. Each window shows its own.
    internal void ShowCommandPalette()
    {
        if (_palette is { IsOpen: true } open)
        {
            open.Dismiss();
            return;
        }

        _frecency ??= new PaletteFrecencyStore(Path.Combine(AppStorage.DataFolder, "quick-switcher.json"));
        var model = new PaletteModel(_front?.ConnectionId ?? Guid.Empty, _frecency);
        var palette = new CommandPalette(Root, model);
        palette.Committed += OnPaletteCommitted;
        palette.Dismissed += (_, _) =>
        {
            _palette = null;
            model.Dispose();
        };
        _palette = palette;
        palette.Show();
        _ = LoadPaletteAsync(model);
    }

    private async Task LoadPaletteAsync(PaletteModel model)
    {
        var items = new List<PaletteItem>();
        if (Workspace is { } workspace)
        {
            try
            {
                items.AddRange(await workspace.BuildPaletteItemsAsync(CancellationToken.None));
            }
            catch (TableProException)
            {
                // The catalog could not be read; the palette still offers connections and commands.
            }
        }

        var snapshot = await _workbench.Library.GetSnapshotAsync();
        _paletteConnections = snapshot.Connections;
        foreach (var saved in snapshot.Connections)
        {
            if (saved.Id is not { } id)
            {
                continue;
            }

            items.Add(new PaletteItem
            {
                FrecencyKey = "connection:" + id,
                Name = saved.Name,
                Kind = PaletteItemKind.Connection,
                Subtitle = _workbench.EngineName(saved.EngineId),
                Payload = id.ToString(),
            });
        }

        items.AddRange(await PastQueryItemsAsync());

        var (commands, invoke) = PaletteCommands.Build(AcceleratedItems());
        _paletteCommands = invoke;
        items.AddRange(commands);

        items.AddRange(PaletteSettings.Build());

        model.SetItems(items);
    }

    // The front connection's and the shown project's, as the history pane scopes them.
    private async Task<IReadOnlyList<PaletteItem>> PastQueryItemsAsync()
    {
        if (await _workbench.GetHistoryAsync() is not { } history)
        {
            return [];
        }

        // A row opens in the workspace only while it shows; from Connections or Settings it opens its connection first.
        var own = _front is { } front && ReferenceEquals(Workspace, front.View) ? front.ConnectionId : null;
        try
        {
            var found = await history.PastQueriesAsync(own ?? _front?.ConnectionId, _workbench.ActiveProject, QuickOpenIndex.MaxResults);
            return PalettePastQueries.Items(
                found,
                own,
                (connection, database) => database is null ? connection : Strings.Format("PaletteQueryPlace", connection, database));
        }
        catch (TableProException)
        {
            // The history could not be read; the palette still offers everything else.
            return [];
        }
    }

    private void OnPaletteCommitted(object? sender, PaletteCommitEventArgs e)
    {
        switch (e.Item.Kind)
        {
            case PaletteItemKind.Connection when e.Item.Payload is { } id
                && _paletteConnections.FirstOrDefault(saved => string.Equals(saved.Id?.ToString(), id, StringComparison.Ordinal)) is { } connection:
                Connect(connection);
                break;
            case PaletteItemKind.Command when e.Item.Action is { } action && _paletteCommands.TryGetValue(action, out var run):
                run();
                break;
            case PaletteItemKind.History when e.Item.HistoryId is { } id:
                _ = OpenPastQueryAsync(e.Item, id);
                break;
            case PaletteItemKind.Setting when e.Item.Action is { } cardKey:
                ShowSettings();
                Settings().ShowCard(cardKey);
                break;
            default:
                Workspace?.CommitPalette(e.Item, e.Intent);
                break;
        }
    }

    private async Task OpenPastQueryAsync(PaletteItem item, long id)
    {
        var shown = item.Target is null ? Workspace : null;
        string? sql;
        try
        {
            sql = await _workbench.GetHistoryAsync() is { } history ? await history.GetStatementAsync(id) : null;
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellAsync(Root, Strings.Get("PastQueryGoneTitle"), Strings.Error(exception.Error));
            return;
        }

        if (sql is null)
        {
            await AppLinkDialogs.TellAsync(Root, Strings.Get("PastQueryGoneTitle"), Strings.Get("PastQueryGone"));
        }
        else if (item.Target is { } target)
        {
            await OpenQueryOnAsync(target, sql);
        }
        else
        {
            shown?.OpenQueryIn(sql, item.DatabaseName);
        }
    }

    // The person picked the query, so unlike a link's it opens without asking.
    private async Task OpenQueryOnAsync(PaletteTarget target, string sql)
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            await _primary.OpenQueryOnAsync(target, sql);
            return;
        }

        SavedConnection? saved;
        try
        {
            saved = (await _workbench.Library.GetSnapshotAsync()).Connections.FirstOrDefault(connection => connection.Id == target.ConnectionId);
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellConnectionFailedAsync(Root, Strings.Error(exception.Error));
            return;
        }

        if (saved is null)
        {
            await AppLinkDialogs.TellConnectionFailedAsync(Root, Strings.Format("LinkNoConnection", target.ConnectionId));
            return;
        }

        await QueueLinkTargetAsync(ConnectSaved(saved), new LinkTarget.Query(sql, target.DatabaseName));
    }

    private void OnCloseTab(object sender, RoutedEventArgs e) => Workspace?.CloseActiveTab();

    private void OnReopenTab(object sender, RoutedEventArgs e) => Workspace?.ReopenClosedTab();

    private void OnMoveTab(object sender, RoutedEventArgs e) => Workspace?.MoveActiveTabToNewWindow();

    private void OnShowSettings(object sender, RoutedEventArgs e) => ShowSettings();

    // Exit ends the app from any window; the primary saves every window as it closes.
    private async void OnExit(object sender, RoutedEventArgs e) => await _primary.RequestCloseAsync();

    // Undo and redo reach the grid's row edits when it, not the editor, had focus last; otherwise the SQL editor.
    private void OnUndo(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is { GridIsTarget: true, CanUndoEdit: true } tab)
        {
            tab.UndoEdit();
            return;
        }

        RunEditorCommand(EditorCommand.Undo);
    }

    private void OnRedo(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is { GridIsTarget: true, CanRedoEdit: true } tab)
        {
            tab.RedoEdit();
            return;
        }

        RunEditorCommand(EditorCommand.Redo);
    }

    private void OnCut(object sender, RoutedEventArgs e) => Workspace?.ActiveTab?.Editor?.Cut();

    private async void OnCopy(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TerminalTabView terminal:
                terminal.Copy();
                break;
            case { MessagesTarget: { } messages }:
                messages.CopySelectionToClipboard();
                break;
            case { GridIsTarget: true, Grid: { } grid }:
                await grid.CopySelectionAsync();
                break;
            case { Editor: { } editor }:
                editor.Copy();
                break;
            default:
                break;
        }
    }

    // A grid that takes rows gets them when it had focus last, or when the tab has no editor to paste text into.
    private async void OnPaste(object sender, RoutedEventArgs e)
    {
        var tab = Workspace?.ActiveTab;
        if (tab is TerminalTabView terminal)
        {
            await terminal.PasteAsync();
            return;
        }

        if (tab is { GridRows: { CanPaste: true } rows } && (tab.GridIsTarget || tab.Editor is null))
        {
            await rows.PasteAsync();
            return;
        }

        if (tab?.Editor is { } editor)
        {
            await editor.PasteAsync();
        }
    }

    // Copy with headers and Copy as are the grid's own, so they reach it wherever the keyboard is.
    private async void OnCopyWithHeaders(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab?.Grid is { } grid)
        {
            await grid.CopySelectionAsync(withHeaders: true);
        }
    }

    private async void OnCopyAsCsv(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Csv);

    private async void OnCopyAsCsvWithHeaders(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.CsvWithHeaders);

    private async void OnCopyAsJson(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Json);

    private async void OnCopyAsMarkdown(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Markdown);

    private async void OnCopyAsInsert(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Insert);

    private async void OnCopyAsInClause(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.InClause);

    private async Task CopyRowsAsAsync(CopyAs format)
    {
        if (Workspace?.ActiveTab?.GridRows is { } rows && rows.CanCopyAs(format))
        {
            await rows.CopyAsAsync(format);
        }
    }

    private void OnSelectAll(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is TerminalTabView terminal)
        {
            terminal.SelectAll();
            return;
        }

        if (Workspace?.ActiveTab?.MessagesTarget is { } messages)
        {
            messages.SelectAll();
            messages.Focus(FocusState.Programmatic);
            return;
        }

        if (Workspace?.ActiveTab is { GridIsTarget: true, Grid: { } grid })
        {
            grid.SelectAll();
            grid.Focus(FocusState.Programmatic);
            return;
        }

        RunEditorCommand(EditorCommand.SelectAll);
    }

    // Find reaches the grid's rows when the grid, not the editor, had focus last.
    private void OnFind(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is TerminalTabView terminal)
        {
            terminal.OpenFind();
            return;
        }

        if (Workspace?.ActiveTab is { GridIsTarget: true } tab && FindableResults(tab) is { CanFind: true } results)
        {
            results.OpenFind();
            return;
        }

        RunEditorCommand(EditorCommand.Find);
    }

    private void OnReplace(object sender, RoutedEventArgs e) => RunEditorCommand(EditorCommand.Replace);

    private void OnSwitchDatabase(object sender, RoutedEventArgs e) => Workspace?.OpenDatabaseMenu();

    private async void OnNewDatabase(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.NewDatabaseAsync().ConfigureAwait(true);
        }
    }

    private async void OnNewSchema(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.NewSchemaAsync().ConfigureAwait(true);
        }
    }

    private void OnNewTable(object sender, RoutedEventArgs e) => Workspace?.NewTable();

    private async void OnExportDatabase(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ExportDatabaseAsync().ConfigureAwait(true);
        }
    }

    private async void OnImportSqlFile(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ImportSqlFileAsync().ConfigureAwait(true);
        }
    }

    private void OnProcesses(object sender, RoutedEventArgs e) => Workspace?.OpenProcesses();

    private void OnERDiagram(object sender, RoutedEventArgs e) => Workspace?.OpenDiagram(null);

    private async void OnServerSettings(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ShowServerSettingsAsync().ConfigureAwait(true);
        }
    }

    // The command itself, not its key: under a preset the key may run something else (docs/decisions/0025).
    private void RunEditorCommand(EditorCommand command)
    {
        if (Workspace?.ActiveTab?.Editor is { } editor)
        {
            editor.Run(command);
            // Find and Replace put the keyboard in the find bar's box, which a focus on the editor would take back.
            if (command is not (EditorCommand.Find or EditorCommand.Replace))
            {
                editor.Focus(FocusState.Programmatic);
            }
        }
    }

    private void OnShowConnections(object sender, RoutedEventArgs e)
    {
        if (_home is null)
        {
            _primary.Activate();
            _primary.OnShowConnections(sender, e);
            return;
        }

        ShowHome();
        _home.FocusSearch();
    }

    private void OnToggleObjects(object sender, RoutedEventArgs e)
    {
        Workspace?.ToggleObjects();
        UpdateCommands();
    }

    private void OnFilterObjects(object sender, RoutedEventArgs e) => Workspace?.FocusFilter();

    private void OnToggleWrapText(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is { WrapsText: { } wraps } tab)
        {
            tab.SetWrapsText(!wraps);
        }

        UpdateCommands();
    }

    private async void OnToggleHistory(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ToggleHistoryAsync();
        }

        UpdateCommands();
    }

    private async void OnToggleSavedQueries(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ToggleSavedQueriesAsync();
        }

        UpdateCommands();
    }

    private void OnToggleAssistant(object sender, RoutedEventArgs e)
    {
        Workspace?.ToggleAssistant();
        UpdateCommands();
    }

    private void OnAiReview(object sender, RoutedEventArgs e) => Workspace?.AskAssistant(AiAction.Review);

    private void OnAiExplain(object sender, RoutedEventArgs e) => Workspace?.AskAssistant(AiAction.Explain);

    private void OnAiOptimize(object sender, RoutedEventArgs e) => Workspace?.AskAssistant(AiAction.Optimize);

    private void OnExplainPlan(object sender, RoutedEventArgs e) => Workspace?.ExplainPlan();

    private async void OnSaveQuery(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.SaveQueryAsync();
        }
    }

    private async void OnExportResults(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ExportAsync();
        }
    }

    private void OnFilterRows(object sender, RoutedEventArgs e) => (Workspace?.ActiveTab as TableTabView)?.ToggleFilter();

    private async void OnHighlightRules(object sender, RoutedEventArgs e)
    {
        if (FindableResults(Workspace?.ActiveTab) is { } results)
        {
            await results.EditHighlightRulesAsync();
        }
    }

    // The rows a tab's Find and highlight rules reach: a query's result, or a table's rows while Data shows.
    private static ResultsPane? FindableResults(ITabContent? tab) => tab switch
    {
        QueryTabView query => query.FindableResults,
        TableTabView table => table.FindableResults,
        _ => null,
    };

    private async void OnRefresh(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.RefreshAsync();
        }
    }

    private async void OnEditConnection(object sender, RoutedEventArgs e)
    {
        if (_front is not null)
        {
            await EditAsync(_front);
        }
    }

    private async void OnReconnect(object sender, RoutedEventArgs e)
    {
        if (_front is { } open)
        {
            await ReconnectAsync(open);
        }
    }

    private async Task ReconnectAsync(OpenConnection open)
    {
        if (await _primary.SavedToReopenAsync(open) is { } saved)
        {
            await _primary.ReopenTogetherAsync(saved);
            return;
        }

        if (await LetGoAsync(open))
        {
            await open.ConnectAsync(byPerson: true);
        }
    }

    private async void OnDisconnect(object sender, RoutedEventArgs e)
    {
        if (_front is { } open)
        {
            await CloseConnectionAsync(open);
        }
    }

    private void OnRun(object sender, RoutedEventArgs e) => Workspace?.ActiveTab?.Run();

    private void OnRunStatement(object sender, RoutedEventArgs e) => (Workspace?.ActiveTab as QueryTabView)?.RunStatement();

    private void OnStop(object sender, RoutedEventArgs e) => Workspace?.ActiveTab?.Stop();

    private async void OnFormatQuery(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab?.Editor is { } editor)
        {
            editor.Focus(FocusState.Programmatic);
            await editor.FormatAsync().ConfigureAwait(true);
        }
    }

    // A table tab saves its pending changes, a query tab its .sql file, through Save As when it has none; otherwise the
    // window's Truncate and Drop that wait for Save.
    private async void OnSaveChanges(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView { CanSave: true } table:
                await table.SaveAsync();
                break;
            case QueryTabView query:
                await query.SaveAsync();
                break;
            case NewTableTabView { CanSave: true } newTable:
                await newTable.SaveAsync();
                break;
            default:
                if (Workspace is { HasPendingChanges: true } workspace)
                {
                    await workspace.SavePendingAsync();
                }

                break;
        }
    }

    private async void OnSaveAs(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is QueryTabView query)
        {
            await query.SaveAsAsync();
        }
    }

    private async void OnDiscardChanges(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView { CanDiscard: true } table:
                await table.DiscardAsync();
                break;
            case QueryTabView { CanDiscardRows: true } query:
                await query.DiscardRowsAsync();
                break;
            case NewTableTabView { CanDiscard: true } newTable:
                await newTable.DiscardAsync();
                break;
            default:
                if (Workspace is { HasPendingChanges: true } workspace)
                {
                    await workspace.DiscardPendingAsync();
                }

                break;
        }
    }

    private async void OnPreviewSql(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView { CanPreview: true } table:
                await table.PreviewAsync();
                break;
            case QueryTabView { CanPreviewRows: true } query:
                await query.PreviewRowsAsync();
                break;
            case NewTableTabView { CanPreview: true } newTable:
                await newTable.PreviewAsync();
                break;
            default:
                if (Workspace is { HasPendingChanges: true } workspace)
                {
                    await workspace.PreviewPendingAsync();
                }

                break;
        }
    }

    private void OnAddRow(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView table:
                table.AddRow();
                break;
            case QueryTabView query:
                query.AddRow();
                break;
            default:
                break;
        }
    }

    private void OnDuplicateRow(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView table:
                table.DuplicateRows();
                break;
            case QueryTabView query:
                query.DuplicateRows();
                break;
            default:
                break;
        }
    }

    private void OnDeleteRows(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView table:
                table.DeleteRows();
                break;
            case QueryTabView query:
                query.DeleteRows();
                break;
            default:
                break;
        }
    }

    private async void OnDocumentation(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(SettingsView.DocumentationUri);

    private async void OnReportIssue(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(SettingsView.IssuesUri);

    private async void OnOpenSample(object sender, RoutedEventArgs e) => await OpenSampleAsync();

    private void OnSetupGuide(object sender, RoutedEventArgs e) => ShowSetupGuide();

    private void OnAbout(object sender, RoutedEventArgs e)
    {
        ShowSettings();
        _primary.Settings().ShowAbout();
    }
}
