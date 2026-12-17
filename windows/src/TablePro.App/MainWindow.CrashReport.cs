using System.ComponentModel;
using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App;

// The report a crash left on this PC, offered once on the next launch (docs/decisions/0057).
public sealed partial class MainWindow
{
    private string? _crashReport;

    internal void StartCrashReport()
    {
        if (!IsPrimary)
        {
            return;
        }

        if (CrashReports.TakeUnannounced(CrashLog.ReportsFolder) is not { } report)
        {
            return;
        }

        _crashReport = report;
        CrashBar.Title = Strings.Get("CrashBarTitle");
        CrashBar.Message = Strings.Get("CrashBarMessage");
        CrashBar.IsOpen = true;
    }

    private void OnCrashBarShowReport(object sender, RoutedEventArgs e)
    {
        if (_crashReport is not { } report)
        {
            return;
        }

        try
        {
            using var explorer = Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{report}\"")
            {
                UseShellExecute = true,
            });
        }
        catch (Exception exception) when (exception is Win32Exception or InvalidOperationException)
        {
            CrashLog.Write(exception);
            return;
        }

        CrashBar.IsOpen = false;
    }

    private void OnCrashBarClosed(InfoBar sender, InfoBarClosedEventArgs args)
    {
        _crashReport = null;
    }
}
