using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class FingerprintCodeLayoutTests
{
    private static QrModules Code(params string[] rows) =>
        new(rows.Length, [.. rows.SelectMany(row => row.Select(module => module == '#'))]);

    [Fact]
    public void AFingerprintCodeTakesFourPixelsAModuleInsideTheMacsSide()
    {
        var layout = FingerprintCodeLayout.For(new QrModules(29, new bool[29 * 29]));

        Assert.Equal(4, layout.ModuleSide);
        Assert.Equal(148, layout.Side);
        Assert.Equal(16, layout.Margin);
        Assert.True(layout.Side <= FingerprintCodeLayout.MaxSide);
    }

    [Fact]
    public void DarkModulesSideBySideDrawAsOneRun()
    {
        var layout = FingerprintCodeLayout.For(Code("##.", ".##", "#.#"));

        Assert.Equal(
            [new ModuleRun(0, 0, 2), new ModuleRun(1, 1, 2), new ModuleRun(2, 0, 1), new ModuleRun(2, 2, 1)],
            layout.Runs);
    }

    [Fact]
    public void ALightCodeDrawsNoRun()
    {
        Assert.Empty(FingerprintCodeLayout.For(Code("...", "...", "...")).Runs);
    }

    [Fact]
    public void TheLargestCodeKeepsAWholePixelAModule()
    {
        var layout = FingerprintCodeLayout.For(new QrModules(177, new bool[177 * 177]));

        Assert.Equal(1, layout.ModuleSide);
        Assert.Equal(185, layout.Side);
    }

    [Fact]
    public void ModulesThatAreNotASquareAreRefused()
    {
        Assert.Throws<ArgumentException>(() => FingerprintCodeLayout.For(new QrModules(3, new bool[8])));
        Assert.Throws<ArgumentException>(() => FingerprintCodeLayout.For(new QrModules(0, [])));
    }
}
