namespace TablePro.Terminal.Model.Tests;

public sealed class CellGridTests
{
    [Fact]
    public void ACellIsWholePixelsAtTheDisplaysScale()
    {
        var grid = CellGrid.FromFont(advance: 8.4, lineHeight: 17, scale: 1.5, paddingDips: 4);

        Assert.Equal(new CellGrid(13, 26, 6, 6), grid);
    }

    [Fact]
    public void TheGridFitsInsideThePadding()
    {
        var grid = new CellGrid(10, 20, 5, 5);

        Assert.Equal((79, 23), grid.Fit(800, 480));
        Assert.Equal((1, 1), grid.Fit(0, 0));
    }

    [Fact]
    public void APointPastTheEdgeTakesTheLastCell()
    {
        var grid = new CellGrid(10, 20, 5, 5);

        Assert.Equal((0, 0), grid.CellAt(2, 2, 80, 24));
        Assert.Equal((3, 1), grid.CellAt(39, 44, 80, 24));
        Assert.Equal((79, 23), grid.CellAt(5000, 5000, 80, 24));
    }

    [Fact]
    public void ALightBackgroundGetsDarkerAnsiColors()
    {
        Assert.Equal(16, TerminalColors.AnsiFor(new Rgb(255, 255, 255)).Count);
        Assert.Empty(TerminalColors.AnsiFor(new Rgb(0x1E, 0x1E, 0x1E)));
        Assert.Equal(new Rgb(0x12, 0x34, 0x56), Rgb.FromPacked(0x123456FF));
        Assert.Equal(0xFF, Rgb.Alpha(0x123456FF));
    }
}
