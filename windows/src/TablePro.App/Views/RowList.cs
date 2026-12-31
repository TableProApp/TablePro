using System.Collections.ObjectModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;

namespace TablePro.App.Views;

// Merges what a read brought into the rows a tree or a list shows, without the keyboard focus ever leaving it.
internal static class RowList
{
    // Returns the key of the focused row when it left its place, which a tree may hold somewhere else.
    public static string? Merge<TRow>(Control list, ObservableCollection<TRow> shown, IReadOnlyList<TRow> next, Control otherwise)
        where TRow : class, IMergedRow<TRow>
    {
        var focused = FocusedRow(list);
        var path = focused is not null && Item(list, focused) is TRow item
            ? RowMerge.PathTo(shown, row => ReferenceEquals(row, item))
            : [];
        string? left = null;
        if (focused is not null && path.Count > 0)
        {
            // Before the row goes, since the focus of a removed row jumps to the window's first control.
            var stays = RowMerge.Neighbor(shown, next, path);
            if (stays.Count == 0 || !ReferenceEquals(stays[^1], path[^1]))
            {
                left = path[^1].RowKey;
                if (stays.Count == 0 || !Focus(list, stays[^1], focused.FocusState))
                {
                    otherwise.Focus(focused.FocusState);
                }
            }

            path = stays;
        }

        // A list at its top stays there, where a row added first would otherwise land above what shows.
        var first = Viewer(list) is { VerticalOffset: > 0 } ? null : shown.FirstOrDefault();
        RowMerge.Into(shown, next, [.. path.Select(row => row.RowKey)]);
        if (first is not null && shown.Count > 0 && !ReferenceEquals(first, shown[0]))
        {
            list.UpdateLayout();
            Viewer(list)?.ChangeView(null, 0, null, disableAnimation: true);
        }

        return left;
    }

    public static bool Focus(Control list, object item, FocusState state) =>
        Row(list, item)?.Focus(state == FocusState.Unfocused ? FocusState.Programmatic : state) == true;

    // The row the keyboard is on, null when the focus is elsewhere.
    public static SelectorItem? FocusedRow(Control list)
    {
        SelectorItem? row = null;
        for (var element = list.XamlRoot is { } root ? FocusManager.GetFocusedElement(root) as DependencyObject : null;
            element is not null;
            element = VisualTreeHelper.GetParent(element))
        {
            if (ReferenceEquals(element, list))
            {
                return row;
            }

            row ??= element as SelectorItem;
        }

        return null;
    }

    private static SelectorItem? Row(Control list, object item) => (list switch
    {
        TreeView tree => tree.ContainerFromItem(item),
        ItemsControl items => items.ContainerFromItem(item),
        _ => null,
    }) as SelectorItem;

    private static object? Item(Control list, DependencyObject row) => list switch
    {
        TreeView tree => tree.ItemFromContainer(row),
        ItemsControl items => items.ItemFromContainer(row),
        _ => null,
    };

    private static ScrollViewer? Viewer(DependencyObject root)
    {
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            var child = VisualTreeHelper.GetChild(root, index);
            if ((child as ScrollViewer ?? Viewer(child)) is { } found)
            {
                return found;
            }
        }

        return null;
    }
}
