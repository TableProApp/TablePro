using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class InstallScopeTests
{
    private const string Family = "TableProApp.TablePro_8wekyb3d8bbwe";
    private const string Folder = @"C:\Users\Ada\AppData\Local\TablePro";

    [Fact]
    public void TheStoreAppSaysSo()
    {
        Assert.Equal(new WindowsInstall.Store(), InstallScope.Of(fromStore: true, Family, givenFolder: null, Folder));
        Assert.Equal(new WindowsInstall.Store(), InstallScope.Of(fromStore: true, Family, givenFolder: Folder, Folder));
    }

    [Fact]
    public void ADirectPackageGoesByItsFamily() =>
        Assert.Equal(new WindowsInstall.Other(Family), InstallScope.Of(fromStore: false, Family, givenFolder: null, Folder));

    [Fact]
    public void ABuildWithNoPackageGoesByItsFolder() =>
        Assert.Equal(new WindowsInstall.Other(Folder), InstallScope.Of(fromStore: false, packageFamily: null, givenFolder: null, Folder));

    [Fact]
    public void AFolderGivenToAPackageKeepsItApart() =>
        Assert.Equal(new WindowsInstall.Other(Folder), InstallScope.Of(fromStore: false, Family, givenFolder: Folder, Folder));
}
