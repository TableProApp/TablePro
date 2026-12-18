using System.ComponentModel;
using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App;

// The report a crash left, offered once at the next launch (docs/decisions/0057).
public sealed partial class MainWindow
{
    private string? _crashReport;

    internal void StartCrashReport()
    {
        if (!IsPrimary || CrashReports.TakeUnannounced(CrashLog.ReportsFolder) is not { } report)
        {
            return;
        }

        _crashReport = report;
        CrashBar.IsOpen = true;
    }

    private void OnCrashBarShowReport(object sender, RoutedEventArgs e)
    {
        if (_crashReport is not { } report)
        {
            return;
        }

        // By full path: a bare explorer.exe would be looked up in the working directory first.
        var explorer = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
        try
        {
            using var process = Process.Start(new ProcessStartInfo(explorer, $"/select,\"{report}\""));
        }
        catch (Exception exception) when (exception is Win32Exception or InvalidOperationException)
        {
            CrashLog.Write(exception);
            return;
        }

        CrashBar.IsOpen = false;
    }

    private void OnCrashBarClosed(InfoBar sender, InfoBarClosedEventArgs args) => _crashReport = null;
}
