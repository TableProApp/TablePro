using TablePro.Editor.Model;
using TablePro.Editor.Model.Vim;
using TablePro.Testing;
using Windows.System;

namespace TablePro.Editor.Tests;

// A snippet read by the core and filled in with the editor's keys; the model's tests cover the fields' tracking.
public sealed class SnippetTests
{
    private const string Join = "SELECT ${1:*} FROM ${2:t} AS ${3:a} WHERE ${3}.id = ${4:1};${0}";

    private static string Selected(SqlEditor editor) =>
        string.Join("|", editor.Model.Selections.Select(selection =>
            editor.Document.GetText(selection.Start, selection.Length)));

    private static bool Key(SqlEditor editor, VirtualKey key, bool shift = false) =>
        editor.HandleKey(key, control: false, shift, alt: false);

    [Fact]
    public Task TabAndShiftTabMoveBetweenTheFieldsAndTypingFillsEveryCopy() => WinUiApp.RunAsync(async () =>
    {
        var editor = new SqlEditor { Text = "sel" };
        try
        {
            Assert.True(await EditorHost.ShowAsync(editor), "the editor drew no frame");

            editor.InsertSnippet(Join, 0, 3);

            Assert.Equal("SELECT * FROM t AS a WHERE a.id = 1;", editor.Document.GetText());
            Assert.True(editor.IsSnippetActive);
            Assert.Equal("*", Selected(editor));
            Assert.True(Key(editor, VirtualKey.Tab));
            Assert.Equal("t", Selected(editor));
            Assert.True(Key(editor, VirtualKey.Tab));
            Assert.Equal("a|a", Selected(editor));
            editor.TypeText("x");
            Assert.Equal("SELECT * FROM t AS x WHERE x.id = 1;", editor.Document.GetText());
            Assert.True(Key(editor, VirtualKey.Tab, shift: true));
            Assert.Equal("t", Selected(editor));
            Assert.True(Key(editor, VirtualKey.Tab));
            Assert.True(Key(editor, VirtualKey.Tab));
            Assert.Equal("1", Selected(editor));
            Assert.True(Key(editor, VirtualKey.Tab));

            Assert.False(editor.IsSnippetActive);
            Assert.Equal(editor.Document.Length, editor.Model.Primary.Active);
            Assert.True(editor.Model.Primary.IsEmpty);
        }
        finally
        {
            EditorHost.Clear();
            editor.Dispose();
        }
    });

    [Fact]
    public Task EscapeLeavesSnippetModeAndTabIndentsAgain() => WinUiApp.RunAsync(async () =>
    {
        var editor = new SqlEditor();
        try
        {
            Assert.True(await EditorHost.ShowAsync(editor), "the editor drew no frame");
            editor.InsertSnippet("INSERT INTO ${1:t} VALUES (${2:v});", 0, 0);

            Assert.True(Key(editor, VirtualKey.Escape));

            Assert.False(editor.IsSnippetActive);
            Assert.Equal("t", Selected(editor));
            Assert.True(Key(editor, VirtualKey.Tab));
            Assert.Equal("INSERT INTO " + new string(' ', 4) + " VALUES (v);", editor.Document.GetText());
        }
        finally
        {
            EditorHost.Clear();
            editor.Dispose();
        }
    });

    [Fact]
    public Task WithVimInInsertModeTabMovesAndEscapeLeavesBothModes() => WinUiApp.RunAsync(async () =>
    {
        var editor = new SqlEditor { IsVimEnabled = true };
        try
        {
            Assert.True(await EditorHost.ShowAsync(editor), "the editor drew no frame");
            Assert.True(editor.RouteVimText("i", shift: false));
            editor.InsertSnippet("UPDATE ${1:t} SET ${2:c} = 1;", 0, 0);

            Assert.True(editor.HandleVimKey(VirtualKey.Tab, control: false, shift: false, alt: false));
            Assert.Equal("c", Selected(editor));
            Assert.True(editor.HandleVimKey(VirtualKey.Escape, control: false, shift: false, alt: false));

            Assert.False(editor.IsSnippetActive);
            Assert.False(editor.Vim!.Mode.IsInsert());
            Assert.Equal("UPDATE t SET c = 1;", editor.Document.GetText());
        }
        finally
        {
            EditorHost.Clear();
            editor.Dispose();
        }
    });

    [Fact]
    public Task TextWithNoFieldGoesInWithTheCaretItMarks() => WinUiApp.RunAsync(async () =>
    {
        var editor = new SqlEditor { Text = "cnt" };
        try
        {
            Assert.True(await EditorHost.ShowAsync(editor), "the editor drew no frame");

            editor.InsertSnippet("SELECT COUNT(*) FROM t WHERE ;; LIMIT 1", 0, 3);

            Assert.Equal("SELECT COUNT(*) FROM t WHERE  LIMIT 1", editor.Document.GetText());
            Assert.Equal(29, editor.Model.Primary.Active);
            Assert.False(editor.IsSnippetActive);
            Assert.True(editor.Run(EditorCommand.Undo));
            Assert.Equal("cnt", editor.Document.GetText());
        }
        finally
        {
            EditorHost.Clear();
            editor.Dispose();
        }
    });
}
