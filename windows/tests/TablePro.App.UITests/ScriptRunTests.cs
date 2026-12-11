using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    private const string FailingScript = "SELECT 1 AS a; SELECT nope FROM nowhere; SELECT 3 AS c";

    [Theory]
    [MemberData(nameof(Themes))]
    public void RunAllListsEachStatementAndStopsAtTheFirstFailure(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", FailingScript);
        app.Chord(
            () => app.TryFind("ResultsErrorBar") is { IsOffscreen: false },
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);

        var lines = WaitForLines(app, 3);
        Assert.StartsWith("1. SELECT 1 AS a: ", lines[0], StringComparison.Ordinal);
        Assert.StartsWith("2. SELECT nope FROM nowhere: ", lines[1], StringComparison.Ordinal);
        Assert.Equal("3. SELECT 3 AS c: Not run.", lines[2]);
        Assert.True(app.TryFind("ResultPicker") is null or { IsOffscreen: true });
        app.Screenshot("252-script-failure");

        var first = Line(app, 0);
        app.Click(first, () => Cell(app) == "1");
        Assert.Equal("1", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "1"));
        app.Screenshot("253-script-result");
    }

    // Settings goes on past a failed statement, so the statement after it runs and shows its rows.
    [Theory]
    [MemberData(nameof(Themes))]
    public void RunAllGoesOnPastAFailureWhenSettingsSaysSo(string theme)
    {
        var folder = AppSession.NewDataFolder(theme);
        File.WriteAllText(
            Path.Combine(folder, "settings.json"),
            $$"""{ "theme": "{{theme}}", "setupGuideSeen": true, "scriptErrorPolicy": "Continue" }""");
        using var app = AppSession.Relaunch(folder, theme);

        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", FailingScript);
        app.Chord(
            () => app.TryFind("ResultsErrorBar") is { IsOffscreen: false },
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);

        var lines = WaitForLines(app, 3);
        Assert.StartsWith("3. SELECT 3 AS c: 1 row", lines[2], StringComparison.Ordinal);
        app.Click(Line(app, 2), () => Cell(app) == "3");
        Assert.Equal("3", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "3"));
        app.Screenshot("254-script-continue");
    }

    private static AutomationElement[] Items(AppSession app) =>
        app.Find("ScriptResults").FindAllDescendants(condition => condition.ByControlType(ControlType.ListItem));

    private static AutomationElement Line(AppSession app, int index) => Items(app)[index];

    private static string[] WaitForLines(AppSession app, int count)
    {
        string[] names = [];
        Retry.WhileFalse(
            () => AppSession.Holds(() =>
            {
                names = [.. Items(app).Select(AppSession.TextOf)];
                return names.Length == count;
            }),
            AppSession.Wait,
            throwOnTimeout: false);
        Assert.Equal(count, names.Length);
        return names;
    }

    // The grid is hidden while a line without rows is picked.
    private static string Cell(AppSession app)
    {
        var text = string.Empty;
        AppSession.Holds(() =>
        {
            text = app.TryFind("ResultsGrid") is { IsOffscreen: false } grid ? AppSession.Cell(grid, 0, 0) : string.Empty;
            return true;
        });
        return text;
    }
}
