using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace TablePro.DataGrid;

// Why the focused cell took no edit, said at the cell until it, the view, the data or the focus moves.
public sealed partial class DataGridView
{
    private TeachingTip? _refusal;

    internal TeachingTip? OpenRefusal => _refusal;

    // Made anew for each refusal: a tip keeps the window it first opened in, and a tab can move to another.
    public void ShowRefusal(string reason)
    {
        ArgumentNullException.ThrowIfNull(reason);
        CloseRefusal();
        var (row, column) = (FocusedRow, FocusedColumn);
        if (XamlRoot is null || !Contains(row, column))
        {
            return;
        }
        ScrollIntoView(row, column);
        var frozen = column < _columns.FrozenCount;
        var (left, right) = (_columns.PaneX(column), _columns.PaneX(column) + _columns.Width(column));
        if (!frozen)
        {
            // Of a column wider than the view, the part in view, so the tip stays by it.
            var visible = VisibleArea();
            left = Math.Max(left, visible.Left);
            right = Math.Min(right, visible.Right);
        }
        // The cells are drawn, and a tip needs an element to point at.
        var cell = new Border { Width = Math.Max(0, right - left), Height = RowHeightOf(row) };
        Canvas.SetLeft(cell, left);
        Canvas.SetTop(cell, RowTop(row) - _originY);
        var tip = new TeachingTip
        {
            Target = cell,
            Subtitle = reason,
            PreferredPlacement = TeachingTipPlacementMode.Bottom,
        };
        AutomationProperties.SetAutomationId(tip, "EditRefusedTip");
        AutomationProperties.SetName(tip, reason);
        tip.CloseButtonClick += (_, _) => Focus(FocusState.Programmatic);
        tip.Closed += (_, _) =>
        {
            if (ReferenceEquals(tip, _refusal))
            {
                CloseRefusal();
            }
        };
        cell.Child = tip;
        (frozen ? _frozenWindow : _window).Children.Add(cell);
        // The tip is placed by where its target is, which only a layout pass gives it.
        cell.UpdateLayout();
        _refusal = tip;
        tip.IsOpen = true;
    }

    private void CloseRefusal()
    {
        if (_refusal is not { } tip)
        {
            return;
        }
        _refusal = null;
        tip.IsOpen = false;
        if (tip.Parent is Border { Parent: Panel pane } cell)
        {
            pane.Children.Remove(cell);
        }
    }

    // The tip's close button takes the focus into its popup, and closing the tip then would take the button from the click.
    // An editor that closed as the edit moved on loses its focus to the grid, which is no reason to close either.
    private void OnRefusalFocusLost()
    {
        if (_refusal is null || XamlRoot is null || FocusState != FocusState.Unfocused)
        {
            return;
        }
        var popups = VisualTreeHelper.GetOpenPopupsForXamlRoot(XamlRoot);
        for (var element = FocusManager.GetFocusedElement(XamlRoot) as DependencyObject;
            element is not null;
            element = VisualTreeHelper.GetParent(element))
        {
            foreach (var popup in popups)
            {
                if (ReferenceEquals(popup.Child, element))
                {
                    return;
                }
            }
        }
        CloseRefusal();
    }
}
