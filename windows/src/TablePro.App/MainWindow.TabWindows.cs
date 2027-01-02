using Microsoft.UI;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Tabs moved between windows, and the hidden window kept for the next one dragged out.
public sealed partial class MainWindow
{
    void IWorkspaceHost.TearOut(TabViewItem tab, WindowId window) => _primary.Receive(tab, window);

    void IWorkspaceHost.MoveToNewWindow(TabViewItem tab) => _primary.MoveOut(tab);

    bool IWorkspaceHost.WriteSessionNow() => _primary.WriteSession();

    bool IWorkspaceHost.ShowShared(QueryTabView query)
    {
        foreach (var window in _primary.AllWindows.Where(window => !window._isSpare && !window._closing).ToList())
        {
            foreach (var open in window._open)
            {
                if (open.View.SharedTab(query) is not { } tab)
                {
                    continue;
                }

                window.Select(open);
                open.View.BringForward(tab);
                window.Activate();
                return true;
            }
        }

        return false;
    }

    IReadOnlyList<Views.CompareSource> Views.IWorkspaceHost.CompareSources() =>
    [
        .. _primary.AllWindows
            .SelectMany(window => window._open)
            .Where(open => open.View.OpenSession is not null)
            .DistinctBy(open => open.Session)
            .Select(open => new Views.CompareSource(open.Title, open.View.OpenSession!)),
    ];

    void Views.IWorkspaceHost.OpenSessionsChanged()
    {
        foreach (var open in _primary.AllWindows.SelectMany(window => window._open).ToList())
        {
            open.View.CompareSourcesChanged();
        }
    }

    // The front connection alone would miss the primary strip while another rail item is in front.
    IEnumerable<WorkspaceView> IWorkspaceHost.WorkspacesOf(DatabaseSession session) =>
        _primary.AllWindows
            .SelectMany(window => window._open)
            .Where(open => ReferenceEquals(open.Session, session))
            .Select(open => open.View);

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
}
