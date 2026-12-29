using FlaUI.Core.AutomationElements;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheHomePagePassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("NewConnectionCard");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void EverySettingsPagePassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("SettingsButton").AsButton().Invoke();
        foreach (var page in SettingsPageControls.Keys)
        {
            app.ShowSettingsPage(page);
            app.Find(SettingsPageControls[page]);
            var errors = app.ScanAccessibility();
            Assert.True(errors.Count == 0, page + ": " + string.Join(Environment.NewLine, errors));
        }
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheSetupGuidePassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme, setupGuideSeen: false);
        app.Find("SetupTitle");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheConnectionFormPassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("NewConnectionCard").AsButton().Invoke();
        app.Find("ConnectionForm");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AWorkspacePassesAnAxeScanWithAQueryATableAndThePalette(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        List<string> errors = [];
        var artist = app.FindByName("Artist", app.Find("ObjectTree"));
        app.TypeInto("Query 1", "SELECT Name FROM Genre");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: 25", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        errors.AddRange(app.ScanAccessibility());

        app.Click(artist, () => app.TryFind("TableStatus") is not null);
        app.WaitForCell(app.Find("ResultsGrid"), 0, 1, value => value == "AC/DC");
        app.Click(app.Find("DetailsButton"), () => app.TryFind("DetailsField_1") is not null);
        errors.AddRange(app.ScanAccessibility());

        app.Chord(
            () => app.TryFind("PaletteSearch") is not null,
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.SHIFT,
            VirtualKeyShort.KEY_O);
        errors.AddRange(app.ScanAccessibility());
        Assert.True(errors.Count == 0, string.Join(Environment.NewLine, errors));
    }
}
