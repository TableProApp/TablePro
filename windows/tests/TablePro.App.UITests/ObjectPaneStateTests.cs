using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // SQLite reads the file's header again before each read, and refuses a file without one.
    private const int SqliteHeaderLength = 100;

    [Theory]
    [MemberData(nameof(Themes))]
    public void ARefreshThatCannotReadTheObjectsSaysWhyAndTriesAgain(string theme)
    {
        var folder = AppSession.NewDataFolder(theme);
        var database = AppSession.SampleDatabase(folder);
        using var app = AppSession.LaunchWith(folder, theme, database);
        app.FindByName("Album", app.Find("ObjectTree"));
        Assert.Null(app.TryFind("ObjectsEmptyText"));

        var header = SwapHeader(database, new byte[SqliteHeaderLength]);
        app.Chord(() => app.TryFind("ObjectsTryAgainButton") is not null, VirtualKeyShort.F5);
        app.FindByName("Couldn't read the objects", app.Find("ObjectsErrorBar"));
        Assert.Null(app.TryFind("ObjectsEmptyText"));
        app.Screenshot("434-object-pane-read-failed");

        SwapHeader(database, header);
        app.Find("ObjectsTryAgainButton").AsButton().Invoke();

        app.FindByName("Tables, 11", app.Find("ObjectTree"));
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("ObjectsTryAgainButton") is null,
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    private static byte[] SwapHeader(string database, byte[] header)
    {
        using var stream = new FileStream(
            database, FileMode.Open, FileAccess.ReadWrite, FileShare.ReadWrite | FileShare.Delete);
        var old = new byte[header.Length];
        stream.ReadExactly(old);
        stream.Position = 0;
        stream.Write(header);
        return old;
    }
}
