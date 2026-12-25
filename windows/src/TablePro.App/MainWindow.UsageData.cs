using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;

namespace TablePro.App;

// The daily app_opened and the bar that says usage data is shared (docs/decisions/0062-usage-data.md).
public sealed partial class MainWindow
{
    // The primary's alone, once its window is up.
    internal void StartUsageData()
    {
        if (_workbench.UsageData is not { } usage)
        {
            return;
        }

        var timer = DispatcherQueue.CreateTimer();
        timer.IsRepeating = false;
        timer.Interval = UsageData.OpenedDelay;
        timer.Tick += (_, _) =>
        {
            usage.AppOpened(OpenEngines());
            timer.Interval = UsageData.OpenedInterval;
            timer.Start();
        };
        timer.Start();
        _workbench.SettingsChanged += OnUsageDataSettingsChanged;
        Closed += (_, _) =>
        {
            timer.Stop();
            _workbench.SettingsChanged -= OnUsageDataSettingsChanged;
        };
        UsageDataBar.IsOpen = usage.IsSharing && !_workbench.Settings.UsageDataNoticeSeen;
    }

    // One for each session, which the windows its tabs were moved into share.
    private List<string> OpenEngines() =>
    [
        .. AllWindows
            .SelectMany(window => window._open)
            .Select(open => open.Session)
            .OfType<Interop.DatabaseSession>()
            .Distinct()
            .Select(session => session.EngineId),
    ];

    // The switch in Settings answers the bar too.
    private void OnUsageDataSettingsChanged(object? sender, EventArgs e)
    {
        if (_workbench.Settings.UsageDataNoticeSeen)
        {
            UsageDataBar.IsOpen = false;
        }
    }

    private void OnUsageDataBarSettings(object sender, RoutedEventArgs e)
    {
        UsageDataBar.IsOpen = false;
        ShowSettings();
        _primary.Settings().ShowCard(SettingsPage.General, "ShareUsageDataCard");
    }

    // Until it is closed it comes back at the next launch.
    private void OnUsageDataBarClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        _workbench.UpdateSettings(settings => settings with { UsageDataNoticeSeen = true });
}
