using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// What the window's one export, import or catalog change is doing, and the button that stops it.
public sealed partial class ActivityBar : UserControl
{
    private WorkspaceActivity? _activity;

    public ActivityBar() => InitializeComponent();

    internal void Attach(WorkspaceActivity activity) => _activity = activity;

    internal void ShowRunning(string message) => Show(InfoBarSeverity.Informational, message, running: true);

    internal void ShowEnded(InfoBarSeverity severity, string message) => Show(severity, message, running: false);

    internal void Close() => ExportBar.IsOpen = false;

    // A run that ended with nothing to say leaves no bar; one that said how it ended keeps it.
    internal void CloseIfRunning()
    {
        if (ExportBar.Severity == InfoBarSeverity.Informational && !ExportBar.IsClosable)
        {
            ExportBar.IsOpen = false;
        }
    }

    // Only the text and the bar change, so Narrator is not read the bar again for every count.
    internal void ShowRows(string name, long rows, long? total)
    {
        if (_activity is not { IsBusy: true } || !ExportBar.IsOpen)
        {
            return;
        }

        if (total is { } all && all > 0)
        {
            ExportBar.Message = Strings.Plural("ExportRunningRowsOf", all, name, rows, all);
            ShowProgress(rows, all);
        }
        else
        {
            ExportBar.Message = Strings.Plural("ExportRunningRows", rows, name, rows);
        }
    }

    internal void ShowDump(string name, DumpProgress progress)
    {
        if (_activity is not { IsBusy: true } || !ExportBar.IsOpen || progress.TablesTotal <= 0)
        {
            return;
        }

        var rows = Strings.Plural("DumpRows", progress.Rows, progress.Rows);
        ExportBar.Message = Strings.Plural(
            "DumpRunningTables", progress.TablesTotal, name, progress.TablesDone, progress.TablesTotal, rows);
        ShowProgress(progress.TablesDone, progress.TablesTotal);
    }

    private void ShowProgress(double done, double all)
    {
        ExportProgress.IsIndeterminate = false;
        ExportProgress.Maximum = all;
        ExportProgress.Value = Math.Min(done, all);
    }

    private void Show(InfoBarSeverity severity, string message, bool running)
    {
        ExportBar.Severity = severity;
        ExportBar.Message = message;
        ExportBar.IsClosable = !running;
        ExportProgress.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        ExportProgress.IsIndeterminate = true;
        CancelExportButton.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        ExportBar.IsOpen = false;
        // A closed InfoBar keeps its margin, so OnClosed collapses the bar, also for the close just above.
        ExportBar.Visibility = Visibility.Visible;
        ExportBar.IsOpen = true;
    }

    private void OnClosed(InfoBar sender, InfoBarClosedEventArgs args) => ExportBar.Visibility = Visibility.Collapsed;

    private void OnCancel(object sender, RoutedEventArgs e) => _activity?.Cancel();
}
