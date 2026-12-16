namespace TablePro.Terminal.Model.Tests;

public sealed class TerminalDragAutoscrollTests
{
    private const double Top = 6;
    private const double Bottom = 6 + 24 * 20;

    [Theory]
    [InlineData(Top, 0)]
    [InlineData(Bottom, 0)]
    [InlineData(200, 0)]
    [InlineData(Top - 1, -1)]
    [InlineData(Top - 20, -2)]
    [InlineData(Bottom + 1, 1)]
    [InlineData(Bottom + 45, 3)]
    public void APointerPastAnEdgeScrollsARowAndOneMoreForEachRowFurtherOut(double pointerY, int rows)
    {
        Assert.Equal(rows, TerminalDragAutoscroll.Rows(pointerY, Top, Bottom, cellHeight: 20));
    }

    [Fact]
    public void AStepNeverPassesTheMostRows()
    {
        Assert.Equal(-TerminalDragAutoscroll.MaxRows, TerminalDragAutoscroll.Rows(-5000, Top, Bottom, 20));
        Assert.Equal(TerminalDragAutoscroll.MaxRows, TerminalDragAutoscroll.Rows(5000, Top, Bottom, 20));
    }

    [Fact]
    public void AGridWithNoRowHeightNeverScrolls()
    {
        Assert.Equal(0, TerminalDragAutoscroll.Rows(-100, Top, Bottom, 0));
    }
}
