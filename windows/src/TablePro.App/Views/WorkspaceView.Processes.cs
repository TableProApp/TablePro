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

    // One list per window is enough, so asking again shows the one open.
    public void OpenProcesses()
    {
        if (!CanShowProcesses)
        {
            return;
        }

        if (Tabs.TabItems.OfType<TabViewItem>().FirstOrDefault(item => item.Content is ProcessesTabView) is { } open)
        {
            Tabs.SelectedItem = open;
            return;
        }

        AddProcesses(null);
    }

    private void AddProcesses(int? index)
    {
        if (_share is not { } share || !CanShowProcesses)
        {
            return;
        }

        var view = new ProcessesTabView(share);
        AddTab(view, Symbol.List, index);
        view.Load();
    }
}
