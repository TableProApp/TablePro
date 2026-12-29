using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ThePaletteOffersAPastQueryAndOpensItInANewTab(string theme)
    {
        const string Past = "SELECT Name FROM Genre WHERE GenreId < 4;";
        using var app = AppSession.Launch(theme);

        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", Past);
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: 3", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);

        // The history keeps a run once its tab is idle, so the pane showing it means the palette can read it.
        app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Query history") is not null);
        app.Click(app.FindMenuItem("Query history"), () => app.TryFind("HistoryList") is { IsOffscreen: false });
        app.FindByNamePrefix(Past, app.Find("HistoryList"));

        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuCommandPalette") is not null);
        app.Click(app.Find("MenuCommandPalette"), () => app.TryFind("PaletteSearch") is not null);
        app.Find("PaletteSearch").AsTextBox().Text = "genreid < 4";
        AutomationElement Row() => app.FindByName(Past, app.Find("PaletteResults"));
        Assert.True(Retry.WhileFalse(
            () => AppSession.Holds(() => Row() is { IsOffscreen: false } row && row.BoundingRectangle.Height > 0),
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Screenshot("363-palette-past-query");

        bool Opened() => app.Find("Tabs").FindFirstDescendant(condition => condition.ByName("Query 2")) is not null;
        app.Click(Row(), Opened);
        Assert.True(Retry.WhileTrue(() => app.TryFind("PaletteSearch") is not null, AppSession.Wait, throwOnTimeout: false).Success);
        Assert.Equal(Past, AppSession.EditorText(app.FindEditor("Query 2")).TrimEnd('\r', '\n'));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ThePaletteOpensTheSectionThatHoldsTheDataFolder(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuCommandPalette") is not null);
        app.Click(app.Find("MenuCommandPalette"), () => app.TryFind("PaletteSearch") is not null);
        app.Find("PaletteSearch").AsTextBox().Text = "data folder";
        AutomationElement Row() => app.FindByName("Open the data folder", app.Find("PaletteResults"));
        Assert.True(Retry.WhileFalse(
            () => AppSession.Holds(() => Row() is { IsOffscreen: false } row && row.BoundingRectangle.Height > 0),
            AppSession.Wait,
            throwOnTimeout: false).Success);

        app.Click(Row(), () => app.TryFind("SettingsPage") is not null);
        Assert.NotNull(Retry.WhileNull(
            () => app.TryFind("DataFolderCard") is { IsOffscreen: false } card ? card : null, AppSession.Wait, throwOnTimeout: false).Result);
    }
}
