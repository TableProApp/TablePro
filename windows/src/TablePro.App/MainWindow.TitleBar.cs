using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;

namespace TablePro.App;

// The title bar: its tab strip, the connection's cue and the window's name.
public sealed partial class MainWindow
{
    // A tab window is named for its connection in the taskbar and in Alt+Tab, once it shows.
    private void ShowName(OpenConnection open)
    {
        Title = IsPrimary || _isSpare ? Strings.Get("AppDisplayName") : Strings.Format("TabWindowTitle", open.Title);
        TitleBarConnectionName.Text = open.Title;
        ToolTipService.SetToolTip(TitleBarConnectionName, open.Title);
        ToolTipService.SetToolTip(TitleBarIcon, open.Title);
        ShowCue(open);
    }

    private void ShowCue(OpenConnection? open)
    {
        _cue = open;
        var theme = Root.ActualTheme;
        var tint = open is null ? null : ConnectionCue.Tint(theme, open.Color);
        ConnectionCue.Paint(TitleBarGrid, tint);
        ConnectionCue.Paint(AppMenuBar, tint);
        EnvironmentHost.Child = open is null ? null : ConnectionCue.Label(open.Tags, theme);
        ShowTitleBarEnd();
    }

    private void UpdateCaptionPadding()
    {
        var scale = WindowInterop.Scale(this);
        var rightInset = AppWindow.TitleBar.RightInset;
        var padding = rightInset > 0 ? rightInset / scale : 138;
        DragRegion.Padding = new Thickness(0, 0, padding, 0);
    }

    private void ShowTitleBarEnd()
    {
        // The name and the tags each take a sixth of the title bar at most; the tabs take what is left.
        var share = Math.Clamp(TitleBarGrid.ActualWidth / 6, 72, 240);
        TitleBarConnectionName.MaxWidth = share;
        // Beside the caption buttons a narrow title bar has room for the name or for a tab. A tab window has no rail to
        // mark the connection, so it keeps the name.
        TitleBarConnectionName.Visibility = !IsPrimary || AdaptiveLayout.TitleBarNames(TitleBarGrid.ActualWidth)
            ? Visibility.Visible
            : Visibility.Collapsed;
        EnvironmentHost.MaxWidth = share;
        SupportButton.Visibility = _cue is not null
            && TitleBarGrid.ActualWidth >= SupportButtonMinimumWidth
            && SupportPrompt.Shows(_workbench.HasPaid)
            ? Visibility.Visible
            : Visibility.Collapsed;
    }

    // TabView shares its width between its tabs only when that width changes, so it misses a name or a tag beside them
    // that comes or goes. Setting the width mode shares it again.
    private void OnTitleBarPartSizeChanged(object sender, SizeChangedEventArgs args)
    {
        TitleBarTabs.TabWidthMode = TabViewWidthMode.SizeToContent;
        TitleBarTabs.TabWidthMode = TabViewWidthMode.Equal;
    }

    private void OnTitleBarAddTab(TabView sender, object args)
    {
        if (Workspace is { } workspace)
        {
            workspace.NewQueryTab();
            return;
        }

        if (_front is { } front)
        {
            Select(front);
            front.View.NewQueryTab();
        }
    }

#pragma warning disable CA1822 // XAML event handler
    private void OnTitleBarTabCloseRequested(TabView sender, TabViewTabCloseRequestedEventArgs args)
#pragma warning restore CA1822
    {
        if (args.Tab is TabViewItem item && TabManager.HolderOf(item) is { } workspace)
        {
            workspace.CloseTab(item);
        }
    }

    bool IWorkspaceHost.Shows(WorkspaceView workspace) => ReferenceEquals(_front?.View, workspace);

    void IWorkspaceHost.RemoveTabs(IReadOnlyList<TabViewItem> tabs)
    {
        var next = TitleBarTabs.SelectedItem as TabViewItem;
        if (next is not null && tabs.Contains(next))
        {
            var holder = TabManager.HolderOf(next);
            var own = TitleBarTabs.TabItems.OfType<TabViewItem>()
                .Where(item => ReferenceEquals(TabManager.HolderOf(item), holder))
                .ToList();
            next = TabStrip.Neighbour(own, next, tabs);
            TitleBarTabs.SelectedItem = next;
        }

        _removingTabs = true;
        try
        {
            foreach (var tab in tabs)
            {
                TitleBarTabs.TabItems.Remove(tab);
            }

            if (!ReferenceEquals(TitleBarTabs.SelectedItem, next))
            {
                TitleBarTabs.SelectedItem = next;
            }
        }
        finally
        {
            _removingTabs = false;
        }
    }

    private void OnTitleBarTabSelectionChanged(object sender, SelectionChangedEventArgs args)
    {
        if (_removingTabs)
        {
            return;
        }

        var next = args.AddedItems.OfType<TabViewItem>().Select(TabManager.HolderOf).FirstOrDefault();
        // The one that has the next tab too shows it below.
        foreach (var removed in args.RemovedItems.OfType<TabViewItem>()
            .Select(WorkspaceView.HolderOf).OfType<WorkspaceView>().Distinct().Where(each => !ReferenceEquals(each, next)))
        {
            removed.ShowActiveTabContent();
        }

        if (args.AddedItems.Count == 0)
        {
            Workspace?.ShowActiveTabContent();
            return;
        }

        if (args.AddedItems[0] is TabViewItem item && TabManager.HolderOf(item) is { } workspace)
        {
            var open = _open.FirstOrDefault(o => ReferenceEquals(o.View, workspace));
            if (open is not null && !ReferenceEquals(open, _front))
            {
                Show(open);
            }

            workspace.ActiveTabSelected();
        }
    }

    private void OnTitleBarTabTearOutWindowRequested(TabView sender, TabViewTabTearOutWindowRequestedEventArgs args)
    {
        var source = args.Tabs.OfType<TabViewItem>().Select(WorkspaceView.HolderOf).FirstOrDefault();
        source?.TearOutWindowRequested(args);
    }

    private void OnTitleBarTabTearOutRequested(TabView sender, TabViewTabTearOutRequestedEventArgs args)
    {
        foreach (var tab in args.Tabs.OfType<TabViewItem>())
        {
            WorkspaceView.HolderOf(tab)?.TearOutRequested(tab);
        }
    }

    private void OnTitleBarExternalTornOutTabsDropping(TabView sender, TabViewExternalTornOutTabsDroppingEventArgs args)
    {
        var dragged = args.Tabs.OfType<TabViewItem>().ToList();
        var (target, _) = DropTarget(sender, args.DropIndex, dragged);
        args.AllowDrop = target is not null;
    }

    private void OnTitleBarExternalTornOutTabsDropped(TabView sender, TabViewExternalTornOutTabsDroppedEventArgs args)
    {
        var dragged = args.Tabs.OfType<TabViewItem>().ToList();
        var (target, index) = DropTarget(sender, args.DropIndex, dragged);
        if (target is null)
        {
            return;
        }

        // The dropped tab shows at once, so its connection comes to the front first.
        if (_open.FirstOrDefault(open => ReferenceEquals(open.View, target)) is { } connection
            && !ReferenceEquals(connection, _front))
        {
            Select(connection);
        }

        target.ReceiveTornTabs(dragged, index);
    }

    private (WorkspaceView? Target, int Index) DropTarget(
        TabView strip, int dropIndex, List<TabViewItem> dragged)
    {
        var items = strip.TabItems.OfType<TabViewItem>().ToList();
        if (items.Count == 0 || dragged.Count == 0)
        {
            return (null, 0);
        }

        dropIndex = Math.Clamp(dropIndex, 0, items.Count);
        foreach (var candidate in _open.Select(open => open.View).Distinct())
        {
            if (!candidate.AcceptsTornTabs(dragged))
            {
                continue;
            }

            var own = items.Where(item => ReferenceEquals(TabManager.HolderOf(item), candidate)).ToList();
            if (own.Count == 0)
            {
                continue;
            }

            var first = items.IndexOf(own[0]);
            var last = items.IndexOf(own[^1]);
            if (dropIndex < first || dropIndex > last + 1)
            {
                continue;
            }

            return (candidate, own.Count(item => items.IndexOf(item) < dropIndex));
        }

        return (null, 0);
    }

    private static void CollapseTabContent(TabView tabs)
    {
        for (var i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(tabs); i++)
        {
            var child = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(tabs, i);
            if (child is Border border && border.Name == "TabContentBorder")
            {
                border.Visibility = Visibility.Collapsed;
                return;
            }

            if (child is FrameworkElement fe)
            {
                CollapseTabContentInner(fe);
            }
        }
    }

    private static void CollapseTabContentInner(DependencyObject parent)
    {
        for (var i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(parent, i);
            if (child is Border border && border.Name == "TabContentBorder")
            {
                border.Visibility = Visibility.Collapsed;
                return;
            }

            CollapseTabContentInner(child);
        }
    }
}
