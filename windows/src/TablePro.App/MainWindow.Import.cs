using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Importing and exporting connections, which the Connections page reports.
public sealed partial class MainWindow
{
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
}
