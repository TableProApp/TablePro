using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    private const int ChinookTableCount = 11;
    private const int ExtraTableCount = 510;
    private const int LargeTableCount = ChinookTableCount + ExtraTableCount;

    [Theory]
    [MemberData(nameof(Themes))]
    public void AFolderPast500TablesShowsItsPageTheWholeListAndAFilteredTable(string theme)
    {
        var folder = AppSession.NewDataFolder(theme);
        var database = AppSession.SampleDatabase(folder);
        const string scriptName = "zz-tables.sql";
        WriteLargeCatalogScript(Path.Combine(folder, scriptName));
        using var app = AppSession.LaunchWith(folder, theme, database);

        var tree = app.Find("ObjectTree");
        app.FindByName("Album", tree);
        app.HandOverFrom(folder, scriptName);
        app.FindByName(scriptName);
        Assert.True(Retry.WhileFalse(
            () => AppSession.EditorText(app.Find("SqlEditor")).Contains("CREATE TABLE", StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false).Success);

        app.FindEditor(scriptName).Focus();
        app.Chord(() => ScriptHasStarted(app), VirtualKeyShort.CONTROL, VirtualKeyShort.ENTER);
        var ran = AppSession.WaitForText(
            app.Find("QueryStatus"),
            value => value.StartsWith($"{ExtraTableCount} statements ran", StringComparison.Ordinal));
        Assert.StartsWith($"{ExtraTableCount} statements ran", ran, StringComparison.Ordinal);

        app.Chord(
            () => tree.FindFirstDescendant(condition => condition.ByName($"Tables, {LargeTableCount}")) is not null,
            VirtualKeyShort.F5);
        app.FindByName($"Tables, {LargeTableCount}", tree).Patterns.ExpandCollapse.Pattern.Expand();
        app.FindByName("Album", tree);

        app.Front();
        app.FindByName("Album", tree).Focus();
        Keyboard.Type(VirtualKeyShort.END);
        Keyboard.Type(VirtualKeyShort.UP);
        Keyboard.Type(VirtualKeyShort.UP);
        Assert.True(
            Retry.WhileFalse(
                    () => tree.FindFirstDescendant(condition => condition.ByName("zz_0489")) is not null,
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
            "The last table of the first page did not show.");
        Assert.Null(tree.FindFirstDescendant(condition => condition.ByName("zz_0490")));
        var showAll = app.FindByName($"Show all {LargeTableCount}", tree);
        app.FindByName("Type in the filter box to find the rest", tree);
        app.Screenshot("393-large-catalog-page");

        app.Click(showAll, () => WholeFolderListed(app));
        Assert.Equal($"Tables: {LargeTableCount}", TextOfId(app, "ListHeaderText"));
        var back = app.Find("BackToTreeButton");
        Assert.Equal("Back to the object tree", back.Name);
        Assert.False(back.IsOffscreen);
        app.Screenshot("394-large-catalog-list");

        back.AsButton().Invoke();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("ObjectTree") is { IsOffscreen: false },
            AppSession.Wait,
            throwOnTimeout: false).Success);

        SetSidebarFilter(app, "zz_0510");
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("ObjectList") is { IsOffscreen: false }
                && TextOfId(app, "ListHeaderText") == "Matches: 1",
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Click(
            app.FindByName("zz_0510", app.Find("ObjectList")),
            () => app.TryFind("TableStatus") is not null);
        var rows = AppSession.WaitForText(
            app.Find("TableStatus"),
            value => value.StartsWith("Rows: 0", StringComparison.Ordinal));
        Assert.StartsWith("Rows: 0", rows, StringComparison.Ordinal);
        app.Screenshot("395-large-catalog-filter");

        SetSidebarFilter(app, string.Empty);
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("ObjectTree") is { IsOffscreen: false },
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    private static bool ScriptHasStarted(AppSession app)
    {
        var status = TextOfId(app, "QueryStatus");
        return status.StartsWith("Running", StringComparison.Ordinal)
            || status.StartsWith($"{ExtraTableCount} statements ran", StringComparison.Ordinal);
    }

    private static bool WholeFolderListed(AppSession app) =>
        app.TryFind("ObjectList") is { IsOffscreen: false }
        && app.TryFind("ObjectTree") is null or { IsOffscreen: true }
        && TextOfId(app, "ListHeaderText") == $"Tables: {LargeTableCount}";

    private static string TextOfId(AppSession app, string automationId)
    {
        var text = string.Empty;
        AppSession.Holds(() =>
        {
            text = app.TryFind(automationId) is { } element ? AppSession.TextOf(element) : string.Empty;
            return true;
        });
        return text;
    }

    private static void SetSidebarFilter(AppSession app, string text)
    {
        var filter = app.Find("ObjectFilter");
        var edit = filter.FindFirstDescendant(condition => condition.ByControlType(ControlType.Edit));
        (edit ?? filter).AsTextBox().Text = text;
    }

    private static void WriteLargeCatalogScript(string path)
    {
        var lines = new string[ExtraTableCount];
        for (var number = 1; number <= lines.Length; number++)
        {
            lines[number - 1] = $"CREATE TABLE zz_{number:0000} (id INTEGER);";
        }

        File.WriteAllLines(path, lines);
    }
}
