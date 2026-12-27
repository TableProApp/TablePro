namespace TablePro.DataGrid.Model.Tests;

public sealed class GridWheelTests
{
    [Theory]
    [InlineData(-120, 96)]
    [InlineData(120, -96)]
    [InlineData(-240, 192)]
    [InlineData(-30, 24)]
    public void ANotchGoesAsFarAcrossAsItsLinesGoDown(int delta, double expected) =>
        Assert.Equal(expected, GridWheel.Sideways(delta, lines: 3, rowHeight: 32, viewWidth: 800));

    [Theory]
    [InlineData(uint.MaxValue)]
    [InlineData(100u)]
    public void ANotchNeverPassesOneView(uint lines) =>
        Assert.Equal(800, GridWheel.Sideways(-120, lines, rowHeight: 32, viewWidth: 800));

    [Theory]
    [InlineData(0, 125)]
    [InlineData(110, 181.25)]
    [InlineData(220, 200)]
    [InlineData(900, 200)]
    public void ATurnSlowsIntoItsPlace(int milliseconds, double expected) =>
        Assert.Equal(expected, GridWheel.Position(100, 200, TimeSpan.FromMilliseconds(milliseconds)));

    [Theory]
    [InlineData(96, 0)]
    [InlineData(0, 96)]
    public void ATurnNeverStopsAPartOfAPixelShortOfItsPlace(double from, double to)
    {
        for (var elapsed = TimeSpan.Zero; elapsed < GridWheel.GlideTime; elapsed += TimeSpan.FromMicroseconds(100))
        {
            var rest = Math.Abs(to - GridWheel.Position(from, to, elapsed));
            Assert.True(rest is 0 or >= 0.5, $"{rest} px short after {elapsed.TotalMilliseconds} ms");
        }
    }

    [Fact]
    public void WindowsSetToScrollNoLinesScrollsNone() =>
        Assert.Equal(0, GridWheel.Sideways(-120, lines: 0, rowHeight: 32, viewWidth: 800));
}
