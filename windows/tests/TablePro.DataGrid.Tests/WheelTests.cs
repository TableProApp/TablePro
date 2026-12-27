using Microsoft.UI.Xaml;

namespace TablePro.DataGrid.Tests;

public sealed class WheelTests
{
    [Fact]
    public Task ATurnMovesTheColumnsAndKeepsTheRows() => WinUiHost.RunAsync(async () =>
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

        grid.ScrollSideways(120);
        Assert.False(grid.IsGliding, "a turn at the edge had somewhere to go");
        Assert.Equal(top, grid.VisibleArea().Top);
    });

    [Fact]
    public Task AnotherScrollEndsATurn() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());

        grid.ScrollSideways(-120);
        grid.ScrollTo(1000, 0);

        Assert.False(grid.IsGliding);
        await WinUiHost.NextFrameAsync();
        await WinUiHost.NextFrameAsync();
        Assert.Equal(1000, grid.VisibleArea().Left, 1.0);
    });

    [Fact]
    public Task NewDataEndsATurnAndShowsFromTheLeft() => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());

        grid.ScrollSideways(-120);
        await WinUiHost.NextFrameAsync();
        grid.SetData(new SyntheticData());

        Assert.False(grid.IsGliding);
        await WinUiHost.NextFrameAsync();
        await WinUiHost.NextFrameAsync();
        Assert.Equal(0, grid.VisibleArea().Left);
    });

    [Fact]
    public Task RowsThatArriveLeaveATurnOnItsWay() => WinUiHost.RunAsync(async () =>
    {
        var data = new SyntheticData(rows: 30);
        var grid = await WinUiHost.ShowAsync(data);

        grid.ScrollSideways(-120);
        data.RowCount = 5_000;
        grid.RowsChanged();

        Assert.True(grid.IsGliding, "rows that arrived ended the turn");
        await ArriveAsync(grid);
        Assert.True(grid.VisibleArea().Left > 0, "the turn did not move right");
    });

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

    // The glide's last two frames can be any distance apart.
    [Theory]
    [InlineData(0.5)]
    [InlineData(0.049)]
    [InlineData(0.01)]
    [InlineData(0.0005)]
    public Task ATurnsLastFrameReachesTheEdgeFromAnyDistance(double left) => WinUiHost.RunAsync(async () =>
    {
        var grid = await WinUiHost.ShowAsync(new SyntheticData());
        var start = grid.CellBoundsPhysical(0, 1);
        grid.ScrollTo(108, 0);
        await WinUiHost.NextFrameAsync();
        await WinUiHost.NextFrameAsync();
        Assert.Equal(start.X - 108, grid.CellBoundsPhysical(0, 1).X, 1.0);

        grid.ScrollTo(left, 0);
        await WinUiHost.NextFrameAsync();
        grid.ScrollTo(0, 0);
        await WinUiHost.NextFrameAsync();
        await WinUiHost.NextFrameAsync();

        Assert.Equal(start, grid.CellBoundsPhysical(0, 1));
        Assert.Equal(0, grid.Scroller.HorizontalOffset);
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
}
