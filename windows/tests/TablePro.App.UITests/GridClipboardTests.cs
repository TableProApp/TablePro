using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ATableTabCopiesRowsAsAnInListAndPastesCopiedRowsAsNewRowsThatUndoTakesBack(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Artist", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        AppSession.WaitForText(app.Find("TableStatus"), value => value.StartsWith("Rows: 275", StringComparison.Ordinal));
        var grid = app.Find("ResultsGrid");
        var first = app.WaitForCell(grid, 0, 1, value => value.Length > 0);
        var second = app.WaitForCell(grid, 1, 1, value => value.Length > 0);
        var third = app.WaitForCell(grid, 2, 1, value => value.Length > 0);

        // The menu acts on the rows selected; an IN list takes the one column they cover.
        app.Click(CellOf(grid, 0, 1));
        Keyboard.TypeSimultaneously(VirtualKeyShort.SHIFT, VirtualKeyShort.DOWN);
        Keyboard.TypeSimultaneously(VirtualKeyShort.SHIFT, VirtualKeyShort.DOWN);
        app.RightClick(CellOf(grid, 1, 1), () => app.TryFindMenuItem("Copy as") is not null);
        Assert.NotNull(app.TryFindMenuItem("Copy with headers"));
        Assert.NotNull(app.TryFindMenuItem("Paste"));
        var inClause = app.OpenSubmenu("Copy as", "IN clause");
        Assert.NotNull(app.TryFindMenuItem("INSERT statements"));
        app.Screenshot("88-grid-copy-as-menu");
        inClause.Patterns.Invoke.Pattern.Invoke();

        // The list runs as the engine reads it: every row it names is there.
        app.Chord(() => app.TryFind("SqlEditor") is { IsOffscreen: false }, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_1);
        app.TypeInto("Query 1", "SELECT COUNT(*) FROM Artist WHERE Name IN ");
        var editor = app.FindEditor("Query 1");
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_V);
        Assert.True(Retry.WhileFalse(
            () => AppSession.EditorText(app.FindEditor("Query 1")).Contains(Quoted(first), StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false).Success);
        var sql = AppSession.EditorText(editor);
        Assert.Contains(Quoted(second), sql, StringComparison.Ordinal);
        Assert.Contains(Quoted(third), sql, StringComparison.Ordinal);
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: 1", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        Assert.Equal("3", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "3"));

        // Copied names paste into the Name column by its name, from whatever cell the paste starts at, as new rows.
        app.Chord(() => app.TryFind("TableStatus") is { IsOffscreen: false }, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_2);
        grid = app.Find("ResultsGrid");
        app.Click(CellOf(grid, 0, 1));
        Keyboard.TypeSimultaneously(VirtualKeyShort.SHIFT, VirtualKeyShort.DOWN);
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_C);
        app.Click(CellOf(grid, 5, 0));
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_V);
        Assert.Equal(first, app.WaitForCell(grid, 275, 1, value => value == first));
        Assert.Equal(second, app.WaitForCell(grid, 276, 1, value => value == second));
        Assert.Equal("new row", ItemStatusOf(grid, 276, 1));
        app.Screenshot("89-grid-pasted-rows");

        // Both rows went in as one edit, which one Undo takes back.
        app.Click(app.Find("EditMenu"), () => app.TryFind("MenuUndo") is { IsEnabled: true });
        app.Click(app.Find("MenuUndo"), () => grid.Patterns.Grid.Pattern.RowCount.Value == 275);
        Assert.Equal(275, grid.Patterns.Grid.Pattern.RowCount.Value);
    }

    private static string Quoted(string value) => "'" + value.Replace("'", "''", StringComparison.Ordinal) + "'";
}
