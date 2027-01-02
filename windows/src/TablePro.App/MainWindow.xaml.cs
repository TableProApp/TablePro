using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.ConnectionForm;
using TablePro.App.Model;
using TablePro.App.Model.QuickSwitcher;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;
using Windows.Graphics;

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
    private VaultView? _vault;
    private SyncApprovalsView? _approvalsPage;
    private OpenConnection? _front;

    // The connection whose cue the title bar shows, painted again when the theme changes.
    private OpenConnection? _cue;

    // The setup guide while it is the page in front; leaving it by any route ends it (core 0057).
    private SetupView? _setup;
    private bool _launchGateAsked;
    private bool _choosingRail;

    // TabView selects the nearest tab as one leaves, which can be another connection's.
    private bool _removingTabs;
    private EffectiveKeymap? _keysShown;
    private readonly List<KeyboardAccelerator> _rootKeys = [];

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
        AddTabKeys();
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
        ShowVaults();
        ShowProjects();
        WatchUpdates();
        _workbench.RecentFilesChanged += OnRecentFilesChanged;
        _workbench.ProjectChanged += OnProjectChanged;
        _workbench.ScopeChanged += OnProjectChanged;
        _workbench.ScopeReadFailed += OnScopeReadFailed;
        _workbench.SettingsChanged += OnSettingsChanged;
        _workbench.LibraryChanged += OnLibraryChanged;
        _workbench.LibraryPulled += OnLibraryChanged;
        Root.KeyDown += OnRootKeyDown;
        Root.GotFocus += OnRootGotFocus;
        AppMenuBar.GettingFocus += OnMenuBarGettingFocus;
        _workbench.TeamLibraryChanged += OnTeamLibraryChanged;
        _workbench.TeamVaults.Changed += OnVaultsChanged;
        _workbench.TeamLibraryOwners.Discarded += OnTeamLibraryDiscarded;
        _workbench.AccountChanged += OnAccountChanged;
        AppWindow.Closing += OnClosing;
        Closed += OnClosed;
        Closed += (_, _) => _primary.NoteActivation(this, active: false);
    }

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
}
