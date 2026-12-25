using System.Text.RegularExpressions;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // Ctrl+F on the grid searches every row the result holds through the core, counts the matches and steps
    // through them; Escape puts the keyboard back on the grid (windows/docs/decisions/0041).
    [Theory]
    [MemberData(nameof(Themes))]
    public void FindInTheGridCountsEveryMatchAndStepsThroughThem(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", "SELECT TrackId, Name FROM Track ORDER BY TrackId");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: ", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        var grid = app.Find("ResultsGrid");
        Assert.Equal("1", app.WaitForCell(grid, 0, 0, value => value == "1"));
        app.Click(CellOf(grid, 0, 1));

        app.Chord(() => app.TryFind("GridFindBox") is { IsOffscreen: false }, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_F);
        app.Find("GridFindBox").AsTextBox().Text = "love";
        var count = app.Find("GridFindCount");
        var first = AppSession.WaitForText(count, text => MatchPosition().IsMatch(text));
        var total = MatchPosition().Match(first).Groups["total"].Value;
        Assert.StartsWith("1 of ", first, StringComparison.Ordinal);
        // More matches than rows on screen: the search read the whole result, not the rows drawn.
        var matches = int.Parse(
            total.Replace(",", "", StringComparison.Ordinal), System.Globalization.CultureInfo.InvariantCulture);
        Assert.True(matches > 30, first);
        Assert.Contains("Current match", SelectedStatus(grid), StringComparison.Ordinal);
        app.Screenshot("360-grid-find");

        app.Chord(() => AppSession.TextOf(count).StartsWith("2 of ", StringComparison.Ordinal), VirtualKeyShort.RETURN);
        app.Chord(
            () => AppSession.TextOf(count).StartsWith("1 of ", StringComparison.Ordinal),
            VirtualKeyShort.SHIFT,
            VirtualKeyShort.F3);
        app.Find("GridFindBox").AsTextBox().Text = "no track is named like this";
        Assert.Equal("No results", AppSession.WaitForText(count, text => text == "No results"));

        app.Chord(() => app.TryFind("GridFindBox") is null or { IsOffscreen: true }, VirtualKeyShort.ESCAPE);
        Assert.True(grid.Properties.HasKeyboardFocus.ValueOrDefault, "Escape puts the keyboard back on the grid.");
    }

    // The cell menu's Highlight colors the rows where the cell's value is, and the rules editor lists the rule.
    [Theory]
    [MemberData(nameof(Themes))]
    public void AHighlightRuleColorsItsRowsAndTheEditorListsIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Genre", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        Assert.Equal("Rock", app.WaitForCell(grid, 0, 1, value => value == "Rock"));

        app.RightClick(CellOf(grid, 0, 1), () => app.TryFindMenuItem("Highlight") is not null);
        app.OpenSubmenu("Highlight", "Rows where Name = Rock");
        app.Click(app.OpenSubmenu("Rows where Name = Rock", "Red"), () => app.TryFindMenuItem("Red") is null);
        Assert.True(
            Retry.WhileFalse(
                () => ItemStatusOf(grid, 0, 0).Contains("Highlighted red", StringComparison.Ordinal),
                AppSession.Wait,
                throwOnTimeout: false).Success,
            "The rule's row took its color.");
        Assert.DoesNotContain("Highlighted", ItemStatusOf(grid, 1, 0), StringComparison.Ordinal);
        app.Screenshot("361-grid-highlight");

        app.RightClick(CellOf(grid, 2, 1), () => app.TryFindMenuItem("Highlight") is not null);
        app.Click(app.OpenSubmenu("Highlight", "Highlight rules..."), () => app.TryFindMenuItem("Highlight rules...") is null);
        var rule = app.Find("HighlightRule0");
        rule.Patterns.ExpandCollapse.Pattern.Expand();
        Assert.Equal("Rock", app.Find("HighlightRuleValue0").AsTextBox().Text);
        app.Screenshot("362-highlight-rules");
        app.CloseDialog();
    }

    private static string SelectedStatus(AutomationElement grid) =>
        grid.Patterns.Selection.Pattern.Selection.Value.FirstOrDefault()?.Properties.ItemStatus.ValueOrDefault
            ?? string.Empty;

    [GeneratedRegex(@"^\d+ of (?<total>[\d,]+)$")]
    private static partial Regex MatchPosition();
}
