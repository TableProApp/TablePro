using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;

namespace TablePro.App.Views;

// What a results grid's menu holds in every tab, and where it opens.
internal static class GridMenus
{
    public static MenuFlyoutItem Item(string text, bool enabled, Action invoke, Symbol? icon = null)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get(text), IsEnabled = enabled };
        if (icon is { } symbol)
        {
            item.Icon = new SymbolIcon(symbol);
        }

        item.Click += (_, _) => invoke();
        return item;
    }

    // The header menu's Wrap text, checked while the tab's rows wrap, as View > Wrap text is.
    public static ToggleMenuFlyoutItem WrapText(ITabContent tab)
    {
        var wraps = tab.WrapsText ?? false;
        var item = new ToggleMenuFlyoutItem
        {
            Text = Strings.Get("GridMenuWrapText"),
            IsChecked = wraps,
            IsEnabled = tab.WrapsText is not null,
        };
        AutomationProperties.SetAutomationId(item, "GridMenuWrapText");
        item.Click += (_, _) => tab.SetWrapsText(!wraps);
        return item;
    }

    private static readonly (CopyAs Format, string Text)[] CopyFormats =
    [
        (CopyAs.Csv, "GridMenuCopyAsCsv"),
        (CopyAs.CsvWithHeaders, "GridMenuCopyAsCsvWithHeaders"),
        (CopyAs.Json, "GridMenuCopyAsJson"),
        (CopyAs.Markdown, "GridMenuCopyAsMarkdown"),
        (CopyAs.Insert, "GridMenuCopyAsInsert"),
        (CopyAs.InClause, "GridMenuCopyAsInClause"),
    ];

    public static MenuFlyoutItem Copy(DataGridView grid) =>
        Item("GridMenuCopy", grid.RowCount > 0, async () => await grid.CopySelectionAsync().ConfigureAwait(true), Symbol.Copy);

    // Copy, Copy with headers and, over a set's rows, Copy as with the formats the Edit menu has.
    public static void AddCopies(MenuFlyout menu, DataGridView grid, GridRowsClipboard? rows)
    {
        menu.Items.Add(Copy(grid));
        var headers = Item(
            "GridMenuCopyWithHeaders",
            grid.RowCount > 0,
            async () => await grid.CopySelectionAsync(withHeaders: true).ConfigureAwait(true));
        AutomationProperties.SetAutomationId(headers, "GridMenuCopyWithHeaders");
        menu.Items.Add(headers);
        if (rows is null)
        {
            return;
        }

        var copyAs = new MenuFlyoutSubItem { Text = Strings.Get("GridMenuCopyAs"), IsEnabled = grid.RowCount > 0 };
        AutomationProperties.SetAutomationId(copyAs, "GridMenuCopyAs");
        foreach (var (format, text) in CopyFormats)
        {
            // The SQL ones apart, as the Edit menu has them.
            if (format == CopyAs.Insert)
            {
                copyAs.Items.Add(new MenuFlyoutSeparator());
            }

            var item = Item(text, rows.CanCopyAs(format), async () => await rows.CopyAsAsync(format).ConfigureAwait(true));
            AutomationProperties.SetAutomationId(item, text);
            copyAs.Items.Add(item);
        }

        menu.Items.Add(copyAs);
    }

    public static MenuFlyoutItem Paste(GridRowsClipboard rows)
    {
        var item = Item("GridMenuPaste", rows.CanPaste, async () => await rows.PasteAsync().ConfigureAwait(true), Symbol.Paste);
        AutomationProperties.SetAutomationId(item, "GridMenuPaste");
        return item;
    }

    public static MenuFlyoutItem ViewValue(ResultsPane results) =>
        Item("GridMenuViewValue", results.CanViewValue, async () => await results.ViewValueAsync().ConfigureAwait(true));

    // From the keyboard the menu opens at the cell it acts on, not over the editor; a pointer's opens where it was.
    public static void Show(MenuFlyout menu, DataGridView grid, ContextRequestedEventArgs args) =>
        Show(menu, grid, Place(grid, args));

    // Read while the request is raised, for a menu built after an await.
    public static FlyoutShowOptions? Place(DataGridView grid, ContextRequestedEventArgs args)
    {
        if (args.TryGetPosition(grid, out var point))
        {
            return new FlyoutShowOptions { Position = point };
        }

        return grid.FocusedCellMenuPoint() is { } cell ? new FlyoutShowOptions { Position = cell } : null;
    }

    public static void Show(MenuFlyout menu, DataGridView grid, FlyoutShowOptions? options)
    {
        if (options is not null)
        {
            menu.ShowAt(grid, options);
        }
        else
        {
            menu.ShowAt(grid);
        }
    }
}
