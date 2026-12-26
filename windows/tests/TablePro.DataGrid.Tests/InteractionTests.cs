using System.Text;
using Microsoft.UI.Xaml;
using TablePro.DataGrid.Model;
using TablePro.Testing;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;
using Windows.System;

namespace TablePro.DataGrid.Tests;

public sealed class InteractionTests
{
    [Fact]
    public Task KeysMoveTheFocusedCellAndKeepItInView() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        var page = GridNavigation.PageRows(grid.VisibleArea().Height, grid.RowHeight);
        (VirtualKey Key, bool Control, int Row, int Column)[] steps =
        [
            (VirtualKey.Down, false, 1, 0),
            (VirtualKey.Right, false, 1, 1),
            (VirtualKey.PageDown, false, 1 + page, 1),
            (VirtualKey.PageDown, false, 1 + (2 * page), 1),
            (VirtualKey.PageUp, false, 1 + page, 1),
            (VirtualKey.End, false, 1 + page, 199),
            (VirtualKey.Home, false, 1 + page, 0),
            (VirtualKey.End, true, 999_999, 199),
            (VirtualKey.Up, false, 999_998, 199),
            (VirtualKey.Left, true, 999_998, 0),
            (VirtualKey.Home, true, 0, 0),
        ];
        foreach (var (key, control, row, column) in steps)
        {
            Assert.True(grid.HandleKey(key, control, shift: false));
            grid.UpdateLayout();
            await WinUiHost.NextFrameAsync();
            Assert.Equal((row, column), (grid.FocusedRow, grid.FocusedColumn));
            Assert.True(grid.IsCellVisible(row, column), $"{key} left ({row},{column}) out of view");
            var view = grid.VisibleArea();
            Assert.InRange(row * grid.RowHeight, view.Top - 0.5, view.Bottom - grid.RowHeight + 0.5);
        }
    });

    [Fact]
    public Task ASidewaysTurnMovesTheColumnsAndKeepsTheRows() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData(), frozen: 1);
        grid.ScrollTo(0, 10 * grid.RowHeight);
        await WinUiHost.NextFrameAsync();
        var top = grid.VisibleArea().Top;

        grid.ScrollSideways(-120);
        await ArriveAsync(grid);
        var notch = grid.VisibleArea().Left;
        Assert.True(notch > 0, "a turn toward the user did not move right");
        Assert.Equal(notch, grid.Scroller.HorizontalOffset, 1.0);
        Assert.Equal(top, grid.VisibleArea().Top);

        // A second turn before the first arrives adds to where it was going.
        grid.ScrollSideways(-120);
        grid.ScrollSideways(-120);
        await ArriveAsync(grid);
        Assert.Equal(3 * notch, grid.VisibleArea().Left, 2.0);

        grid.ScrollSideways(120 * 4);
        await ArriveAsync(grid);
        Assert.Equal(0, grid.VisibleArea().Left);

        // At the edge it stays, and does not turn into a scroll down or up.
        grid.ScrollSideways(120);
        await ArriveAsync(grid);
        Assert.Equal(0, grid.VisibleArea().Left);
        Assert.Equal(top, grid.VisibleArea().Top);
    });

    [Fact]
    public Task AMoveMadeElsewhereEndsASidewaysTurn() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());

        grid.ScrollSideways(-120);
        grid.ScrollTo(1000, 0);
        await ArriveAsync(grid);
        await WinUiHost.NextFrameAsync();

        Assert.Equal(1000, grid.VisibleArea().Left, 1.0);
    });

    private static async Task ArriveAsync(DataGridView grid)
    {
        for (var i = 0; i < 300 && grid.IsGliding; i++)
        {
            await WinUiHost.NextFrameAsync();
        }
        Assert.False(grid.IsGliding, "the turn never arrived");
        await WinUiHost.NextFrameAsync();
    }

    [Fact]
    public Task AGridThatStartsCollapsedTakesTheWheelOnceShown() => WinUiHost.RunAsync(async () =>
    {
        var grid = new DataGridView { Visibility = Visibility.Collapsed };
        WinUiHost.Window.Content = new Microsoft.UI.Xaml.Controls.Grid { Children = { grid } };
        await WinUiHost.NextFrameAsync();
        await WinUiHost.NextFrameAsync();

        grid.SetData(new SyntheticData());
        grid.Visibility = Visibility.Visible;
        for (var i = 0; i < 300 && grid.WheelRoot is null; i++)
        {
            await WinUiHost.NextFrameAsync();
        }
        Assert.NotNull(grid.WheelRoot);
    });

    [Fact]
    public Task KeysKeepTheFocusedCellInViewOverRowsOfUnevenHeight() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WrapChecks.ShowAsync(new WrapData());
        (VirtualKey Key, bool Control)[] steps =
        [
            (VirtualKey.Down, false),
            (VirtualKey.Down, false),
            (VirtualKey.Right, false),
            (VirtualKey.PageDown, false),
            (VirtualKey.PageDown, false),
            (VirtualKey.PageUp, false),
            (VirtualKey.End, true),
            (VirtualKey.Up, false),
            (VirtualKey.PageUp, false),
            (VirtualKey.Home, true),
        ];
        foreach (var (key, control) in steps)
        {
            var before = grid.FocusedRow;
            Assert.True(grid.HandleKey(key, control, shift: false));
            await WrapChecks.SettleAsync(grid);
            var row = grid.FocusedRow;
            Assert.True(grid.IsCellVisible(row, grid.FocusedColumn), $"{key} left row {row} out of view");
            var view = grid.VisibleArea();
            Assert.InRange(grid.RowTop(row), view.Top - 0.5, view.Bottom - grid.RowHeightOf(row) + 0.5);
            Assert.Equal(view.Top, grid.Scroller.VerticalOffset, 2.0);
            if (key is VirtualKey.PageDown or VirtualKey.PageUp)
            {
                // A page is never more rows than fit: the row it left is still within one view of the row it reached.
                Assert.InRange(Math.Abs(grid.RowTop(row) - grid.RowTop(before)), grid.RowHeight, view.Height);
            }
            WrapChecks.AssertPlaced(grid, key.ToString());
        }
        Assert.Equal((0, 0), (grid.FocusedRow, grid.FocusedColumn));
    });

    [Fact]
    public Task APointAndACellsBoundsFollowRowsOfUnevenHeight() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WrapChecks.ShowAsync(new WrapData(), frozen: 1);
        var x = grid.Columns.PaneX(3) + 5;

        Assert.True(grid.RowHeightOf(0) > grid.RowHeight);
        Assert.Equal((0, 3), grid.HitTest(frozen: false, new Point(x, grid.RowTop(1) - 2)));
        Assert.Equal((1, 3), grid.HitTest(frozen: false, new Point(x, grid.RowTop(1) + 2)));
        Assert.Equal((1, 3), grid.HitTest(frozen: false, new Point(x, grid.RowTop(2) - 2)));
        Assert.Equal((2, 3), grid.HitTest(frozen: false, new Point(x, grid.RowTop(2) + 2)));
        Assert.Equal((1, -1), grid.HitTest(frozen: true, new Point(4, grid.RowTop(2) - 2)));

        var scale = grid.XamlRoot.RasterizationScale;
        var upper = grid.CellBoundsPhysical(0, 3);
        var lower = grid.CellBoundsPhysical(1, 3);
        Assert.Equal(grid.RowHeightOf(0) * scale, upper.Height, 1.0);
        Assert.Equal(grid.RowHeightOf(1) * scale, lower.Height, 1.0);
        Assert.Equal(upper.Bottom, lower.Top, 1.0);
        Assert.Equal(grid.RowHeightOf(0) * scale, grid.RowNumberBoundsPhysical(0).Height, 1.0);
        Assert.Equal(lower.Top, grid.RowNumberBoundsPhysical(1).Top, 1.0);

        grid.HandlePress(frozen: false, new Point(x, grid.RowTop(2) - 3), shift: false);
        Assert.Equal((1, 3), (grid.FocusedRow, grid.FocusedColumn));
        grid.HandlePress(frozen: false, new Point(x, grid.RowTop(3) + 3), shift: true);
        Assert.Equal(new CellRange(1, 3, 3, 3), grid.SelectionRange);
    });

    [Fact]
    public Task TurningWrapOnAndOffKeepsTheFirstRowInViewWhereItWas() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new WrapData());
        await GridChecks.JumpAsync(grid, 0, 400.5 * grid.RowHeight);

        grid.WrapsText = true;
        await WrapChecks.SettleAsync(grid);

        Assert.True(grid.RowHeightOf(400) > grid.RowHeight);
        Assert.Equal(grid.RowTop(400) + (0.5 * grid.RowHeightOf(400)), grid.VisibleArea().Top, 1.5);
        Assert.Equal(grid.VisibleArea().Top, grid.Scroller.VerticalOffset, 2.0);
        WrapChecks.AssertPlaced(grid, "wrap on");

        grid.WrapsText = false;
        await WrapChecks.SettleAsync(grid);

        Assert.Equal(400.5 * grid.RowHeight, grid.VisibleArea().Top, 1.5);
        Assert.Equal(grid.VisibleArea().Top, grid.Scroller.VerticalOffset, 2.0);
        Assert.Equal(grid.RowCount * grid.RowHeight, grid.TotalHeight);
    });

    // The pixel offset was kept, so at row 5,000 a size change from 14 to 20 showed row 3,478.
    [Fact]
    public Task AFontSizeChangeKeepsTheFirstRowInViewWhereItWas() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        grid.ApplyTextScale(1);
        await GridChecks.JumpAsync(grid, 0, 5000.25 * grid.RowHeight);
        var before = grid.RowHeight;

        grid.CellFontSize = 20;
        await WrapChecks.SettleAsync(grid);

        Assert.True(grid.RowHeight > before);
        Assert.Equal(5000.25 * grid.RowHeight, grid.VisibleArea().Top, 1.5);
        Assert.Equal(grid.VisibleArea().Top, grid.Scroller.VerticalOffset, 2.0);
        Assert.Equal(5000, grid.RowWindow.First);

        grid.CellFontSize = 14;
        await WrapChecks.SettleAsync(grid);

        Assert.Equal(5000.25 * before, grid.VisibleArea().Top, 1.5);
        Assert.Equal(grid.VisibleArea().Top, grid.Scroller.VerticalOffset, 2.0);
    });

    // Rows above the view are one line until they are first shown, then as tall as their text.
    [Fact]
    public Task RowsThatGrowAsTheyScrollInFromAboveLeaveTheRowsInViewInPlace() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WrapChecks.ShowAsync(new WrapData());
        await GridChecks.JumpAsync(grid, 0, grid.RowTop(2_000));
        await WrapChecks.SettleAsync(grid);
        var first = grid.RowWindow.First;
        var extent = grid.TotalHeight;

        grid.ScrollTo(0, grid.VisibleArea().Top - (3 * grid.RowHeight));
        await WrapChecks.SettleAsync(grid);

        Assert.Equal(2_000, first);
        Assert.True(grid.TotalHeight > extent);
        Assert.Equal(3 * grid.RowHeight, grid.RowTop(first) - grid.VisibleArea().Top, 1.5);
        Assert.Equal(grid.VisibleArea().Top, grid.Scroller.VerticalOffset, 2.0);
        WrapChecks.AssertPlaced(grid, "scrolled up");
    });

    // A list read again on a timer: the host says where the selected row went, and nothing else moves.
    [Fact]
    public Task DataReadAgainKeepsTheViewTheSortAndTheColumnAndFollowsTheRow() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData(5_000, 12));
        grid.SelectCell(510, 4, extend: false);
        await GridChecks.JumpAsync(grid, 0, 500 * grid.RowHeight);
        grid.Sort = new GridSort(2, SortDirection.Descending);
        var top = grid.VisibleArea().Top;

        grid.ReplaceData(new SyntheticData(4_000, 12), row: 505);
        grid.UpdateLayout();
        await WinUiHost.NextFrameAsync();

        Assert.Equal((505, 4), (grid.FocusedRow, grid.FocusedColumn));
        Assert.Equal(new CellRange(505, 4, 505, 4), grid.SelectionRange);
        Assert.Equal(top, grid.VisibleArea().Top, 1.5);
        Assert.Equal(new GridSort(2, SortDirection.Descending), grid.Sort);
        Assert.Equal(4_000, grid.RowCount);

        grid.SelectCell(3_998, 1, extend: false);
        grid.SelectCell(3_999, 2, extend: true);
        grid.ReplaceData(new SyntheticData(3_999, 12), row: null);
        Assert.Equal(new CellRange(3_998, 1, 3_998, 2), grid.SelectionRange);

        grid.ReplaceData(new SyntheticData(1, 12), row: 0);
        Assert.True(grid.HandleKey(VirtualKey.A, control: true, shift: false));
        grid.ReplaceData(new SyntheticData(2, 12), row: 0);
        Assert.Equal(new CellRange(0, 0, 0, 11), grid.SelectionRange);
    });

    [Fact]
    public Task ShiftExtendsTheSelectionAndControlASelectsEverything() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        grid.SelectCell(10, 4, extend: false);
        grid.HandleKey(VirtualKey.Down, control: false, shift: true);
        grid.HandleKey(VirtualKey.Down, control: false, shift: true);
        grid.HandleKey(VirtualKey.Right, control: false, shift: true);
        Assert.Equal(new CellRange(10, 4, 12, 5), grid.SelectionRange);
        Assert.True(grid.HandleKey(VirtualKey.A, control: true, shift: false));
        Assert.Equal(SelectionKind.All, grid.SelectionKind);
        Assert.Equal(new CellRange(0, 0, 999_999, 199), grid.SelectionRange);
        Assert.False(grid.HandleKey(VirtualKey.Q, control: false, shift: false));
    });

    [Fact]
    public Task AClickPicksACellShiftClickARangeAndTheRowNumbersPickRows() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData(), frozen: 1);
        var rh = grid.RowHeight;
        grid.HandlePress(frozen: false, new Point(grid.Columns.PaneX(3) + 5, (4 * rh) + 5), shift: false);
        Assert.Equal((4, 3), (grid.FocusedRow, grid.FocusedColumn));
        grid.HandlePress(frozen: false, new Point(grid.Columns.PaneX(5) + 5, (8 * rh) + 5), shift: true);
        Assert.Equal(new CellRange(4, 3, 8, 5), grid.SelectionRange);
        grid.HandlePress(frozen: true, new Point(grid.Columns.PaneX(0) + 5, (2 * rh) + 5), shift: false);
        Assert.Equal((2, 0), (grid.FocusedRow, grid.FocusedColumn));
        grid.HandlePress(frozen: true, new Point(4, (6 * rh) + 5), shift: false);
        grid.HandlePress(frozen: true, new Point(4, (9 * rh) + 5), shift: true);
        Assert.Equal(SelectionKind.Rows, grid.SelectionKind);
        Assert.Equal(new CellRange(6, 0, 9, 199), grid.SelectionRange);
    });

    // The host builds its menu on ContextRequested, so the selection must be the cells under the pointer by then.
    [Fact]
    public Task ARightClickOutsideTheSelectionSelectsTheCellAndOneInsideKeepsIt() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData(), frozen: 1);
        var rh = grid.RowHeight;
        grid.SelectCell(2, 2, extend: false);
        grid.SelectCell(4, 4, extend: true);
        var range = new CellRange(2, 2, 4, 4);

        grid.HandleContextRequest(frozen: false, new Point(grid.Columns.PaneX(3) + 5, (3 * rh) + 5));
        Assert.Equal(range, grid.SelectionRange);
        Assert.Equal((4, 4), (grid.FocusedRow, grid.FocusedColumn));
        grid.HandleContextRequest(frozen: false, null);
        Assert.Equal(range, grid.SelectionRange);

        grid.HandleContextRequest(frozen: false, new Point(grid.Columns.PaneX(6) + 5, (8 * rh) + 5));
        Assert.Equal(new CellRange(8, 6, 8, 6), grid.SelectionRange);
        Assert.Equal((8, 6), (grid.FocusedRow, grid.FocusedColumn));
        grid.HandleContextRequest(frozen: true, new Point(grid.Columns.PaneX(0) + 5, (1 * rh) + 5));
        Assert.Equal(new CellRange(1, 0, 1, 0), grid.SelectionRange);

        grid.HandleContextRequest(frozen: true, new Point(4, (5 * rh) + 5));
        Assert.Equal(SelectionKind.Rows, grid.SelectionKind);
        Assert.Equal(new CellRange(5, 0, 5, 199), grid.SelectionRange);
        grid.HandleContextRequest(frozen: false, new Point(grid.Columns.PaneX(6) + 5, (5 * rh) + 5));
        grid.HandleContextRequest(frozen: true, new Point(4, (5 * rh) + 5));
        Assert.Equal(SelectionKind.Rows, grid.SelectionKind);
        Assert.Equal(new CellRange(5, 0, 5, 199), grid.SelectionRange);
    });

    [Fact]
    public Task CopyPutsExcelStyleTsvWithWholeValuesOnTheClipboard() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        grid.SelectCell(6, 2, extend: false);
        grid.SelectCell(7, 5, extend: true);
        Assert.True(await grid.CopySelectionAsync());
        var expected = Expected(new CellRange(6, 2, 7, 5));
        Assert.Equal(expected, await ClipboardTextAsync());
        Assert.Contains(new string('x', 300) + "6", expected, StringComparison.Ordinal);
    });

    [Fact]
    public Task ASelectionLargerThanTheScreenCopiesEveryCellFromTheModel() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        grid.SelectCell(100, 0, extend: false);
        grid.SelectCell(2_099, 11, extend: true);
        Assert.True(await grid.CopySelectionAsync());
        var copied = await ClipboardTextAsync();
        Assert.Equal(2_001, copied.Split("\r\n").Length);
        Assert.Equal(Expected(new CellRange(100, 0, 2_099, 11)), copied);
    });

    [Fact]
    public Task ACopyWhileAnotherProgramHoldsTheClipboardFailsAndTheNextOneCopies() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        grid.SelectCell(3, 2, extend: false);
        using (var held = HeldClipboard.Hold())
        {
            Assert.True(held.IsHeld);
            Assert.False(await grid.CopySelectionAsync());
        }

        Assert.True(await grid.CopySelectionAsync());
        Assert.Equal(Expected(new CellRange(3, 2, 3, 2)), await ClipboardTextAsync());
    });

    [Fact]
    public Task ACopyOfDataTheGridNoLongerShowsIsDropped() => WinUiHost.RunAsync(async () =>
    {
        var old = new SyntheticData(columns: 4);
        var grid = await WinUiHost.ShowAsync(old);
        var before = new DataPackage();
        before.SetText("before the copy");
        Clipboard.SetContent(before);
        grid.SelectAll();

        // As a refresh or a closing tab gives the grid new data and then lets the old set go.
        var copy = grid.CopySelectionAsync();
        grid.SetData(new SyntheticData(rows: 10, columns: 2));
        old.Release();

        Assert.False(await copy);
        Assert.Equal("before the copy", await ClipboardTextAsync());
    });

    [Fact]
    public Task AHeaderClickAsksForASortAndARepeatFlipsIt() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        var requests = new List<GridSort>();
        grid.SortRequested += (_, sort) => requests.Add(sort);
        grid.SortBy(4);
        grid.SortBy(4);
        grid.SortBy(6);
        Assert.Equal([new GridSort(4, SortDirection.Ascending), new GridSort(4, SortDirection.Descending), new GridSort(6, SortDirection.Ascending)], requests);
        grid.UpdateLayout();
        Assert.Equal(SortDirection.Ascending, grid.HeaderCell(6)!.SortDirection);
        Assert.Equal(SortDirection.None, grid.HeaderCell(4)!.SortDirection);
    });

    [Fact]
    public Task ResizingAndFittingAColumnRedrawsTheRows() => WinUiHost.RunAsync(async () =>
    {
        var data = new SyntheticData();
        var grid = await WinUiHost.ShowAsync(data);
        grid.ResizeColumn(2, 300);
        grid.UpdateLayout();
        await WinUiHost.NextFrameAsync();
        Assert.Equal(300, grid.Columns.Width(2));
        Assert.Equal(580, grid.Columns.PaneX(3));
        Assert.True(GridChecks.Check(grid, data).None);
        grid.FitColumn(5);
        Assert.True(grid.Columns.Width(5) > 1000);
        grid.FitColumn(0);
        Assert.InRange(grid.Columns.Width(0), GridColumns.MinimumWidth, 140);
        grid.UpdateLayout();
        await WinUiHost.NextFrameAsync();
        Assert.True(GridChecks.Check(grid, data).None);
    });

    [Fact]
    public Task FrozenColumnsStayInViewWhileTheRestScrolls() => WinUiHost.RunAsync(async () =>
    {
        var data = new SyntheticData();
        var grid = await WinUiHost.ShowAsync(data, frozen: 2);
        await GridChecks.JumpAsync(grid, 9_000, 50_000);
        Assert.True(grid.IsCellVisible(grid.RowWindow.First + 1, 0));
        Assert.True(grid.IsCellVisible(grid.RowWindow.First + 1, 1));
        var problems = GridChecks.Check(grid, data);
        Assert.True(problems.None, problems.ToString());
        var row = (DrawnRow)grid.RealizedFrozenRows[grid.RowWindow.First + 1];
        Assert.Equal((0, 1), (row.DrawnFirst, row.DrawnLast));
        grid.SelectCell(grid.RowWindow.First + 2, 1, extend: false);
        grid.HandleKey(VirtualKey.Right, control: false, shift: false);
        Assert.Equal(2, grid.FocusedColumn);
    });

    [Fact]
    public Task RowsThatArriveLaterAreShownWithoutLosingTheView() => WinUiHost.RunAsync(async () =>
    {
        var data = new SyntheticData(rows: 30);
        var grid = await WinUiHost.ShowAsync(data);
        Assert.Equal(30, grid.RowCount);
        data.RowCount = 5_000;
        grid.RowsChanged();
        await GridChecks.JumpAsync(grid, 0, 4_000 * grid.RowHeight);
        Assert.Equal(5_000, grid.RowCount);
        var problems = GridChecks.Check(grid, data);
        Assert.True(problems.None, problems.ToString());
    });

    private static string Expected(CellRange range)
    {
        var tsv = new StringBuilder();
        for (var row = range.FirstRow; row <= range.LastRow; row++)
        {
            for (var column = range.FirstColumn; column <= range.LastColumn; column++)
            {
                if (column > range.FirstColumn)
                {
                    tsv.Append('\t');
                }
                tsv.Append(SyntheticData.Value(row, column));
            }
            tsv.Append("\r\n");
        }
        return tsv.ToString();
    }

    private static async Task<string> ClipboardTextAsync()
    {
        var content = Clipboard.GetContent();
        return content.Contains(StandardDataFormats.Text) ? await content.GetTextAsync() : "";
    }

    // Shift+F10 and the Menu key give no pointer, so the cell menu opens under the focused cell instead.
    [Fact]
    public Task AMenuFromTheKeyboardOpensUnderTheFocusedCell() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        grid.SelectCell(2, 1, extend: false);
        grid.UpdateLayout();

        var point = grid.FocusedCellMenuPoint();
        var (left, top) = grid.Insets;

        Assert.NotNull(point);
        Assert.InRange(point.Value.X, left + grid.ColumnX(1) - 1, left + grid.ColumnX(1) + 1);
        Assert.InRange(point.Value.Y, top + (3 * grid.RowHeight) - 1, top + (3 * grid.RowHeight) + 1);
    });
}
