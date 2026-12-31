using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.Views;

// Turns a tree's check boxes on and off.
internal static class RowBoxes
{
    public static void Show(TreeView tree, bool shows)
    {
        var rows = RowList.Rows(tree);
        if (rows is not null)
        {
            rows.ContainerContentChanging -= OnRow;
        }

        if (!shows)
        {
            tree.SelectedNodes.Clear();
            if (rows is not null)
            {
                rows.ContainerContentChanging += OnRow;
            }
        }

        tree.SelectionMode = shows ? TreeViewSelectionMode.Multiple : TreeViewSelectionMode.Single;
    }

    // WinUI takes the boxes off the rows in the tree only, so one it kept to use again comes back with its box.
    private static void OnRow(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (!args.InRecycleQueue)
        {
            VisualStateManager.GoToState(args.ItemContainer, "TreeViewMultiSelectDisabled", useTransitions: false);
        }
    }
}
