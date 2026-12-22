using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// Built in each test, since a lone surrogate in a theory's arguments would reach the runner's report.
public sealed class Utf8TextTests
{
    private const char High = '\uD83D';
    private const char Low = '\uDE00';

    [Fact]
    public void PlainTextAndAPairedSurrogateHaveAUtf8Form()
    {
        Assert.True(Utf8Text.CanEncode(string.Empty));
        Assert.True(Utf8Text.CanEncode(@"C:\data\shop.duckdb"));
        Assert.True(Utf8Text.CanEncode($@"C:\data\café {High}{Low}.duckdb"));
    }

    [Fact]
    public void ALoneHighSurrogateHasNone()
    {
        Assert.False(Utf8Text.CanEncode($@"C:\data\shop{High}.duckdb"));
        Assert.False(Utf8Text.CanEncode($@"C:\data\shop{High}"));
    }

    [Fact]
    public void ALoneLowSurrogateHasNone()
    {
        Assert.False(Utf8Text.CanEncode($@"C:\data\shop{Low}.duckdb"));
        Assert.False(Utf8Text.CanEncode($@"C:\data\shop{Low}{High}.duckdb"));
    }
}
