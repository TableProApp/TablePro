using Microsoft.UI.Xaml.Controls;
using TablePro.Interop;

namespace TablePro.App.Views;

// The server's sessions in a tab of their own (docs/decisions/0051).
public sealed partial class WorkspaceView
{
    public bool CanShowProcesses
    {
        get
        {
            try
            {
                return _session?.ServerProcessActions().Count > 0;
            }
            catch (ObjectDisposedException)
            {
                // The window let go of its session while its menu was brought up to date.
                return false;
            }
        }
    }

    // One list per window is enough: a second one is neither opened, reopened nor dropped in from another window.
    private TabViewItem? ProcessesItem =>
        _tabManager.TabItems.FirstOrDefault(item => _tabManager.ContentOf(item) is ProcessesTabView);

    public void OpenProcesses() => AddProcesses(null);

    private void AddProcesses(int? index)
    {
        if (_share is not { } share || !CanShowProcesses)
        {
            return;
        }

        if (ProcessesItem is { } open)
        {
            _tabManager.SelectedItem = open;
            return;
        }

        var view = new ProcessesTabView(share, TabContext);
        AddTab(view, Symbol.List, index);
        view.Load();
    }
}
