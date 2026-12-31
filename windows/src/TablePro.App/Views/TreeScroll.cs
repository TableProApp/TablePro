using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace TablePro.App.Views;

// How far down a tree is scrolled, kept across a rebuild of its rows: clearing them scrolls it to the top.
internal static class TreeScroll
{
    public static double? Offset(TreeView tree) => Viewer(tree)?.VerticalOffset;

    public static void Restore(TreeView tree, double? offset)
    {
        if (offset is not { } value || Viewer(tree) is not { } viewer)
        {
            return;
        }

        tree.UpdateLayout();
        viewer.ChangeView(null, value, null, disableAnimation: true);
    }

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
