using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// The object pane and the pane beside the tabs: beside them where there is room, over them where there is not.
public sealed partial class WorkspaceView
{
    private readonly WorkspaceLayout _layout = new();
    private bool _applyingLayout;
    private bool _showingSide;

    // The pane takes the focus as it opens, so what asked for the filter gives it the focus once the pane has.
    private bool _filterWaitsForPane;

    public bool ObjectsVisible => _layout.Objects.IsOpen;

    // Every workspace shares the width the last one was given.
    public void ApplyPaneWidth()
    {
        _layout.ObjectsWidth = _workbench.ObjectPaneWidth;
        ApplyLayout();
    }

    public void ToggleObjects()
    {
        _layout.ToggleObjects();
        ApplyLayout();
    }

    public void FocusFilter()
    {
        if (!ObjectsVisible)
        {
            _filterWaitsForPane = true;
            _layout.ShowObjects();
            ApplyLayout();
        }

        Sidebar.FocusFilter();
    }

    // Ctrl+K: the database menu, from the pane, which opens for it.
    public void OpenDatabaseMenu()
    {
        if (!CanSwitchDatabase)
        {
            return;
        }

        if (!ObjectsVisible)
        {
            _layout.ShowObjects();
            ApplyLayout();
        }

        _ = Sidebar.ShowDatabaseMenuAsync();
    }

    private void WatchPanes()
    {
        ObjectsSplit.RegisterPropertyChangedCallback(SplitView.IsPaneOpenProperty, (_, _) => OnPaneMoved(ObjectsSplit, _layout.Objects));
        SideSplit.RegisterPropertyChangedCallback(SplitView.IsPaneOpenProperty, (_, _) => OnPaneMoved(SideSplit, _layout.Side));
        ObjectsSplit.RegisterPropertyChangedCallback(SplitView.OpenPaneLengthProperty, (_, _) => OnObjectsResized());
        ObjectsSplit.PaneOpened += (_, _) =>
        {
            if (_filterWaitsForPane)
            {
                _filterWaitsForPane = false;
                Sidebar.FocusFilter();
            }
        };
    }

    private void OnRootSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.NewSize.Width != e.PreviousSize.Width)
        {
            _layout.Resize(e.NewSize.Width);
            ApplyLayout();
        }
    }

    // SplitView closed an overlay itself: a click outside it, Escape or a resize.
    private void OnPaneMoved(SplitView split, SidePaneState pane)
    {
        if (!_applyingLayout && !split.IsPaneOpen && pane.IsOpen)
        {
            _filterWaitsForPane = false;
            pane.Hide();
            CommandsChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private void OnObjectsResized()
    {
        if (_applyingLayout)
        {
            return;
        }

        _workbench.ObjectPaneWidth = ObjectPane.Clamp(ObjectsSplit.OpenPaneLength);
        _layout.ObjectsWidth = _workbench.ObjectPaneWidth;
        ApplyLayout();
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    private void ApplyLayout()
    {
        var (objects, side) = (ObjectsSplit.IsPaneOpen, SideSplit.IsPaneOpen);
        _applyingLayout = true;
        try
        {
            VisualStateManager.GoToState(this, _layout.Objects.IsOverlay ? "ObjectsOver" : "ObjectsBeside", false);
            VisualStateManager.GoToState(this, _layout.Side.IsOverlay ? "SideOver" : "SideBeside", false);
            ObjectsSplitter.Maximum = _layout.MaxObjectsWidth;
            ObjectsSplit.OpenPaneLength = _layout.ObjectsWidth;
            Apply(ObjectsSplit, _layout.Objects);
            Apply(SideSplit, _layout.Side);
        }
        finally
        {
            _applyingLayout = false;
        }

        // What it lists may have changed while there was no room for it; one shown by a command reads its list itself.
        if (!side && SideSplit.IsPaneOpen && !_showingSide)
        {
            OnHistoryRecorded(this, EventArgs.Empty);
            OnSavedQueriesChanged(this, EventArgs.Empty);
        }

        if (objects != ObjectsSplit.IsPaneOpen || side != SideSplit.IsPaneOpen)
        {
            CommandsChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private static void Apply(SplitView split, SidePaneState pane)
    {
        var mode = pane.IsOverlay ? SplitViewDisplayMode.Overlay : SplitViewDisplayMode.Inline;
        if (split.DisplayMode != mode)
        {
            split.IsPaneOpen = false;
            split.DisplayMode = mode;
        }

        split.IsPaneOpen = pane.IsOpen;
    }

    // Over the tabs, a pane that opened something there would cover it.
    private void UncoverTabs()
    {
        if (_layout.Objects.IsOverlay)
        {
            _layout.Objects.Hide();
        }

        if (_layout.Side.IsOverlay)
        {
            _layout.Side.Hide();
        }

        ApplyLayout();
    }

    private void ShowSidePane(UserControl pane) => SidePane.Show(pane);

    private void OnSidePaneShown(object? sender, EventArgs e)
    {
        _layout.Side.Show();
        _showingSide = true;
        ApplyLayout();
        _showingSide = false;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private void HideSidePane()
    {
        _layout.Side.Drop();
        ApplyLayout();
    }
}
