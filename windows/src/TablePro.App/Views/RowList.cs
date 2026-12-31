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
    // Returns where the keyboard belongs once the rows settled, null when it wasn't in the list.
    public static RowFocus? Merge<TRow>(Control list, ObservableCollection<TRow> shown, IReadOnlyList<TRow> next, Control otherwise)
        where TRow : class, IMergedRow<TRow>
    {
        var focused = FocusedRow(list);
        var path = focused is not null && Item(list, focused) is TRow item
            ? RowMerge.PathTo(shown, row => ReferenceEquals(row, item))
            : [];
        RowFocus? place = null;
        if (focused is not null && path.Count > 0)
        {
            // Before the row goes, since the focus of a removed row jumps to the window's first control.
            var stays = RowMerge.Neighbor(shown, next, path);
            if (stays.Count == 0 || !ReferenceEquals(stays[^1], path[^1]))
            {
                if (stays.Count == 0 || !Focus(list, stays[^1], focused.FocusState))
                {
                    otherwise.Focus(focused.FocusState);
                }
            }

            place = new RowFocus(path[^1].RowKey, stays.Count == 0 ? null : stays[^1].RowKey);
            path = stays;
        }

        var selected = (list as ListViewBase)?.SelectedItem;

        // A list at its top stays there, where a row added first would otherwise land above what shows.
        var first = Viewer(list) is { VerticalOffset: > 0 } ? null : shown.FirstOrDefault();
        RowMerge.Into(shown, next, [.. path.Select(row => row.RowKey)]);
        if (list is ListViewBase { SelectedItem: null } items && selected is TRow picked && shown.Contains(picked))
        {
            items.SelectedItem = picked;
        }

        // A list gives the focus to its selected row whenever that one's index changes.
        if (focused is not null && path.Count > 0 && !(FocusedRow(list) is { } now && ReferenceEquals(Item(list, now), path[^1])))
        {
            Focus(list, path[^1], focused.FocusState);
        }

        if (first is not null && shown.Count > 0 && !ReferenceEquals(first, shown[0]))
        {
            list.UpdateLayout();
            Viewer(list)?.ChangeView(null, 0, null, disableAnimation: true);
        }

        return place;
    }

    public static bool Focus(Control list, object item, FocusState state) =>
        Row(list, item)?.Focus(state == FocusState.Unfocused ? FocusState.Programmatic : state) == true;

    public static string? FocusedKey<TRow>(Control list)
        where TRow : class, IMergedRow<TRow> =>
        FocusedRow(list) is { } row ? (Item(list, row) as TRow)?.RowKey : null;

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

    // The list inside a tree, by its base class: Native AOT trims TreeViewList, which no code constructs
    // (windows/docs/decisions/0005-distribution.md).
    public static ListView? Rows(TreeView tree) => Inside<ListView>(tree);

    private static ScrollViewer? Viewer(DependencyObject root) => Inside<ScrollViewer>(root);

    private static T? Inside<T>(DependencyObject root)
        where T : DependencyObject
    {
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            var child = VisualTreeHelper.GetChild(root, index);
            if ((child as T ?? Inside<T>(child)) is { } found)
            {
                return found;
            }
        }

        return null;
    }
}
