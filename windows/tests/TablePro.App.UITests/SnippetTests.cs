using FlaUI.Core.AutomationElements;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

// Snippets in the SQL editor: a built-in and a saved query's keyword from completion, filled in field by field with Tab,
// and a saved query inserted from the Saved queries pane (windows/docs/decisions/0056-snippets-with-tab-stops.md).
public sealed partial class ShellTests
{
    private const string Ranked = "SELECT * FROM ${1:Track} ORDER BY 1 ${2|ASC,DESC|};";

    [Theory]
    [MemberData(nameof(Themes))]
    public void ABuiltInSnippetIsFilledInFieldByFieldWithTab(string theme)
    {
        using var app = AppSession.Launch(theme);
        OpenSample(app);

        app.TypeInto("Query 1", "sel");
        app.FindByNamePrefix("sel, SELECT", app.Find("CompletionList"));
        app.Screenshot("373-snippet-completion");
        app.Chord(
            () => TabLines(app, "Query 1") == "SELECT *\nFROM table_name\nWHERE condition;",
            VirtualKeyShort.TAB);
        Assert.Equal("*", SelectedText(app, "Query 1"));

        app.Chord(() => SelectedText(app, "Query 1") == "table_name", VirtualKeyShort.TAB);
        app.Screenshot("374-snippet-fields");
        app.Chord(() => SelectedText(app, "Query 1") == "*", VirtualKeyShort.SHIFT, VirtualKeyShort.TAB);
        app.Chord(() => SelectedText(app, "Query 1") == "table_name", VirtualKeyShort.TAB);

        // A name typed in a field completes there, and the next Tab goes on to the next field.
        Keyboard.Type("Track");
        app.FindByNamePrefix("Track, ", app.Find("CompletionList"));
        app.Chord(() => app.TryFind("CompletionList") is null or { IsOffscreen: true }, VirtualKeyShort.TAB);
        Assert.Equal("SELECT *\nFROM Track\nWHERE condition;", TabLines(app, "Query 1"));
        app.Chord(() => SelectedText(app, "Query 1") == "condition", VirtualKeyShort.TAB);
        Keyboard.Type("1 = 1");
        Assert.True(Retry.WhileFalse(
            () => TabLines(app, "Query 1") == "SELECT *\nFROM Track\nWHERE 1 = 1;",
            AppSession.Wait,
            throwOnTimeout: false).Success, TabLines(app, "Query 1"));
        Assert.True(CompletionClosed(app));

        // Past the last field the caret goes to the end, and the statement runs as written.
        app.Chord(() => SelectedText(app, "Query 1").Length == 0, VirtualKeyShort.TAB);
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows:", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ASavedQuerysKeywordExpandsWithItsChoicesAndThePaneInsertsItAsASnippet(string theme)
    {
        using var app = AppSession.Launch(theme);
        OpenSample(app);

        app.TypeInto("Query 1", Ranked);
        app.Click(app.Find("QueryMenu"), () => app.TryFindMenuItem("Save query...") is { IsEnabled: true });
        app.Click(app.FindMenuItem("Save query..."), () => app.TryFind("SavedQueryKeywordBox") is not null);
        app.Find("SavedQueryNameBox").AsTextBox().Text = "Tracks ranked";
        var keyword = app.Find("SavedQueryKeywordBox").AsTextBox();
        keyword.Text = "select";
        Assert.NotNull(Retry.WhileNull(() => app.TryFind("SavedQueryKeywordNote"), AppSession.Wait, throwOnTimeout: false).Result);
        keyword.Text = "trk";
        Assert.True(Retry.WhileTrue(() => app.TryFind("SavedQueryKeywordNote") is not null, AppSession.Wait, throwOnTimeout: false).Success);
        app.Screenshot("375-snippet-keyword");
        app.PressDialogButton();
        Assert.True(Retry.WhileTrue(() => app.TryFind("SavedQueryKeywordBox") is not null, AppSession.Wait, throwOnTimeout: false).Success);

        bool Opened(string title) => app.Find("Tabs").FindFirstDescendant(condition => condition.ByName(title)) is not null;
        app.Chord(() => Opened("Query 2"), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_T);
        app.TypeInto("Query 2", "trk");
        app.FindByNamePrefix("trk, Tracks ranked", app.Find("CompletionList"));
        app.Chord(() => TabLines(app, "Query 2") == "SELECT * FROM Track ORDER BY 1 ASC;", VirtualKeyShort.TAB);
        Assert.Equal("Track", SelectedText(app, "Query 2"));

        // A choice field offers its choices as a menu, and the one picked replaces it.
        app.Chord(() => app.TryFindMenuItem("DESC") is not null, VirtualKeyShort.TAB);
        app.Screenshot("376-snippet-choices");
        app.FindMenuItem("DESC").Patterns.Invoke.Pattern.Invoke();
        Assert.True(Retry.WhileFalse(
            () => TabLines(app, "Query 2") == "SELECT * FROM Track ORDER BY 1 DESC;",
            AppSession.Wait,
            throwOnTimeout: false).Success, TabLines(app, "Query 2"));

        // The pane's Insert in editor gives a blank tab the query with its first field selected.
        app.Chord(() => Opened("Query 3"), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_T);
        app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Saved queries") is not null);
        app.Click(app.FindMenuItem("Saved queries"), () => app.TryFind("SavedQueriesTree") is { IsOffscreen: false });
        InsertSaved(app, () => app.FindByNamePrefix("Tracks ranked,", app.Find("SavedQueriesTree")), "Query 3");
        Assert.Equal("SELECT * FROM Track ORDER BY 1 ASC;", TabLines(app, "Query 3"));
        Assert.True(Retry.WhileFalse(
            () => SelectedText(app, "Query 3") == "Track",
            AppSession.Wait,
            throwOnTimeout: false).Success, SelectedText(app, "Query 3"));
        app.Screenshot("377-snippet-from-saved-queries");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void EditingASavedQueryKeepsEveryLine(string theme)
    {
        const string sql = "SELECT *\nFROM table_name\nWHERE condition;";
        using var app = AppSession.Launch(theme);
        OpenSample(app);

        app.TypeInto("Query 1", "sel");
        app.FindByNamePrefix("sel, SELECT", app.Find("CompletionList"));
        app.Chord(() => TabLines(app, "Query 1") == sql, VirtualKeyShort.TAB);
        app.Click(app.Find("QueryMenu"), () => app.TryFindMenuItem("Save query...") is { IsEnabled: true });
        app.Click(app.FindMenuItem("Save query..."), () => app.TryFind("SavedQueryNameBox") is not null);
        app.Find("SavedQueryNameBox").AsTextBox().Text = "Three lines";
        app.PressDialogButton();
        Assert.True(Retry.WhileTrue(() => app.TryFind("SavedQueryNameBox") is not null, AppSession.Wait, throwOnTimeout: false).Success);

        app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Saved queries") is not null);
        app.Click(app.FindMenuItem("Saved queries"), () => app.TryFind("SavedQueriesTree") is { IsOffscreen: false });
        AutomationElement Saved(string name) => app.FindByNamePrefix(name + ",", app.Find("SavedQueriesTree"));
        app.RightClick(() => Saved("Three lines"), () => app.TryFindMenuItem("Edit...") is not null);
        app.Click(app.FindMenuItem("Edit..."), () => app.TryFind("SavedQuerySqlBox") is not null);
        var shown = app.Find("SavedQuerySqlBox").AsTextBox().Text;
        Assert.Equal(sql, shown.Replace("\r\n", "\n", StringComparison.Ordinal).Replace('\r', '\n'));
        app.Screenshot("448-edit-saved-query-lines");
        app.Find("SavedQueryNameBox").AsTextBox().Text = "Renamed";
        app.PressDialogButton();
        Assert.True(Retry.WhileTrue(() => app.TryFind("SavedQuerySqlBox") is not null, AppSession.Wait, throwOnTimeout: false).Success);

        app.Chord(
            () => app.Find("Tabs").FindFirstDescendant(condition => condition.ByName("Query 2")) is not null,
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.KEY_T);
        InsertSaved(app, () => Saved("Renamed"), "Query 2");
        Assert.Equal(sql, TabLines(app, "Query 2"));
    }

    // The text pattern's line breaks are the document's own, which the tests compare as '\n'.
    private static string TabLines(AppSession app, string tab) =>
        AppSession.EditorText(app.FindEditor(tab)).Replace("\r\n", "\n", StringComparison.Ordinal).TrimEnd('\n');

    private static string SelectedText(AppSession app, string tab) =>
        app.FindEditor(tab).Patterns.Text.Pattern.GetSelection() is [var first, ..] ? first.GetText(-1) : string.Empty;
}
