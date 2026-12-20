using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class FileHoldTests
{
    private static readonly FileHold Shop = new(@"C:\data\shop.duckdb", AllowsFileAccess: false, IsReadOnly: false);

    [Theory]
    [InlineData(@"C:\data\SHOP.duckdb", false, false, true, true, false)]
    [InlineData(@"C:\data\shop.duckdb", true, false, true, false, true)]
    [InlineData(@"C:\data\shop.duckdb", false, true, true, false, true)]
    [InlineData(@"C:\data\other.duckdb", false, false, false, false, false)]
    [InlineData(@"C:\data\other.duckdb", true, true, false, false, false)]
    public void TheSameFileOpenedAnotherWayKeepsAConnectionOut(
        string path, bool allowsFileAccess, bool isReadOnly, bool isOf, bool isAs, bool keepsOut)
    {
        var other = new FileHold(path, allowsFileAccess, isReadOnly);

        Assert.Equal(isOf, Shop.IsOf(other));
        Assert.Equal(isAs, Shop.IsAs(other));
        Assert.Equal(keepsOut, Shop.KeepsOut(other));
    }

    [Fact]
    public void ASavedConnectionHoldsItsFileAsItsSettingsSay()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "Shop", "duckdb", string.Empty, 0, Shop.Path, string.Empty, TlsSettings.Disabled);

        Assert.Equal(Shop, FileHold.Of(saved));
        Assert.Equal(
            Shop with { AllowsFileAccess = true, IsReadOnly = true },
            FileHold.Of(saved with { AllowsFileAccess = true, SafeMode = SafeMode.ReadOnly }));
    }
}
