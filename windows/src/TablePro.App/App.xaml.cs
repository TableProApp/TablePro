using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.Interop;

namespace TablePro.App;

public partial class App : Application
{
    private MainWindow? _window;
    private Workbench? _workbench;
    private AppPresence? _presence;
    private bool _closed;

    public App()
    {
        InitializeComponent();
        // Never marked handled: nothing here can tell whether the app is still sound, so it ends as WinUI ends it.
        UnhandledException += (_, args) =>
        {
            CrashLog.WriteCrash(args.Exception);
            _window?.SaveSessionBeforeCrash();
        };
        AppDomain.CurrentDomain.UnhandledException += (_, args) => CrashLog.WriteCrash(args.ExceptionObject as Exception);
        // A faulted task no one awaited ends nothing, so it is only written down.
        TaskScheduler.UnobservedTaskException += (_, args) => CrashLog.Write(args.Exception);
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        // First, so a launch that crashes every time still keeps the reports bounded.
        CrashReports.Prune(CrashLog.ReportsFolder);
        FinishNotifications.Start(DispatcherQueue.GetForCurrentThread());
        FinishNotifications.TabRequested += (_, tab) => _window?.ShowTab(tab);
        var folder = AppStorage.DataFolder;
        Directory.CreateDirectory(folder);
        var core = TableProCore.CreateWithSystemSecrets(
            new HostConfiguration(AppStorage.Version, folder),
            AppStorage.Install);
        var workbench = new Workbench(core, folder);
        _workbench = workbench;
        _presence = AppPresence.Hold(folder);
        // Before the account opens, so its server follows the organization from its first call.
        workbench.StartPolicy(DispatcherQueue.GetForCurrentThread());
        workbench.StartUsageData();
        workbench.StartAccount(
            AccountSetup.Configuration(folder) with { Policy = workbench.Policy },
            new SystemBrowser(DispatcherQueue.GetForCurrentThread()),
            AccountSetup.Portal());
        // Before any window lists a project: the switchers and scoped lists follow the events this read raises.
        _ = workbench.ReadScopeAsync();
        _ = workbench.ForgetLeftTablesAsync();
        _window = new MainWindow(workbench);
        _window.SessionSaved += (_, _) => ReleaseFolder();
        _window.Closed += (_, _) => ReleaseFolder();
        _window.ActivateRestored();
        _window.StartCrashReport();
        _window.StartUpdates();
        _window.StartLicenseAsk();
        _window.StartUsageData();
        _window.StartApprovalNotices();
        workbench.StartMcp(new McpBridge(DispatcherQueue.GetForCurrentThread(), () => _closed ? null : _window));
        // Off the first grid's path: the fallback fonts for non-Latin cells load in the background.
        DataGridView.WarmUpFonts();
        // The login files of the clients a run that crashed left behind.
        _ = TerminalLaunch.SweepAtLaunchAsync();
        if (LaunchRequest() is { IsEmpty: false } request)
        {
            _window.OpenActivation(request);
        }
    }

    // Another launch handed over, with the links and files it was started for, if any.
    internal void Activate(ActivationRequest request)
    {
        // A shut-down app takes no new work, as an update holds the folder while Windows installs and restarts it.
        if (_window is null || _closed || _window.IsEnding)
        {
            return;
        }

        try
        {
            if (!MainWindow.OnlyStartsMcp(request))
            {
                SingleInstance.BringToFront(_window);
            }
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
        }

        if (!request.IsEmpty)
        {
            _window.OpenActivation(request);
        }
    }

    private static ActivationRequest LaunchRequest()
    {
        try
        {
            return ActivationRequests.OfLaunch(AppInstance.GetCurrent().GetActivatedEventArgs());
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
            return ActivationRequest.None;
        }
    }

    // The session is saved by now, so a launch from here on starts its own window instead of handing over to this one.
    private void ReleaseFolder()
    {
        if (_closed)
        {
            return;
        }

        _closed = true;
        // Before the next launch on this folder takes over, which listens on the same port.
        _presence?.Dispose();
        if (_workbench is { } workbench)
        {
            _ = workbench.StopMcpAsync();
        }

        FinishNotifications.Stop();
        try
        {
            SingleInstance.Release();
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
        }
    }
}
