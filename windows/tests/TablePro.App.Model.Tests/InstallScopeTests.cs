namespace TablePro.App.Model.Tests;

public sealed class InstallScopeTests
{
    private const string Family = "TableProApp.TablePro_8wekyb3d8bbwe";
    private const string Folder = @"C:\Users\Ada\AppData\Local\TablePro";

    [Fact]
    public void TheStoreAppHasNone()
    {
        Assert.Null(InstallScope.Of(fromStore: true, Family, givenFolder: null, Folder));
        Assert.Null(InstallScope.Of(fromStore: true, Family, givenFolder: Folder, Folder));
    }

    [Fact]
    public void ADirectPackageGoesByItsFamily() =>
        Assert.Equal(Family, InstallScope.Of(fromStore: false, Family, givenFolder: null, Folder));

    [Fact]
    public void ABuildWithNoPackageGoesByItsFolder() =>
        Assert.Equal(Folder, InstallScope.Of(fromStore: false, packageFamily: null, givenFolder: null, Folder));

    [Fact]
    public void AFolderGivenToAPackageKeepsItApart() =>
        Assert.Equal(Folder, InstallScope.Of(fromStore: false, Family, givenFolder: Folder, Folder));
}
