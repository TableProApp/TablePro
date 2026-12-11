namespace TablePro.Interop.Tests;

// Copy As and a paste of rows through a table tab's editor, over a real SQLite file (core ADR 0093).
public sealed class GridClipboardTests
{
    private static readonly TableName People = new(null, "people");

    [Fact]
    public async Task CopyAsTakesPendingEditsAndNewRowsAsTheGridShowsThem()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);
        editor.SetCell(page.Rows, 0, 2, new CellEdit.Text("first"));
        editor.InsertRow();
        editor.SetCell(page.Rows, 3, 1, new CellEdit.Text("Edsger"));

        var csv = editor.Copy(page.Rows, [0, 3], [1, 2], GridCopyFormat.CsvWithHeaders);
        var json = editor.Copy(page.Rows, [0], [1, 2], GridCopyFormat.Json);
        var markdown = editor.Copy(page.Rows, [3], [1], GridCopyFormat.Markdown);

        Assert.Equal("name,note\r\nAda,first\r\nEdsger,\r\n", csv.Text.ReplaceLineEndings("\r\n"));
        Assert.Equal("text/csv", csv.MimeType);
        Assert.NotNull(csv.Cells);
        Assert.Equal(2L, csv.Rows);
        Assert.Contains("\"note\":\"first\"", json.Text, StringComparison.Ordinal);
        Assert.Contains("| Edsger |", markdown.Text, StringComparison.Ordinal);
    }

    [Fact]
    public async Task InsertAndInClauseCopiesSpeakTheConnectedEngine()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);
        editor.InsertRow();
        editor.SetCell(page.Rows, 3, 1, new CellEdit.Text("Edsger"));

        var insert = editor.CopyAsInsert(page.Rows, [0, 3], [0, 1, 2]);
        var names = editor.CopyInClause(page.Rows, [0, 1, 3], 1);
        var notes = editor.CopyInClause(page.Rows, [0, 2], 2);

        Assert.True(database.Session.SpeaksSql);
        Assert.True(editor.CopiesInserts);
        var lines = insert.Text.Split('\n');
        Assert.Equal("INSERT INTO \"people\" (\"id\", \"name\", \"note\") VALUES (1, 'Ada', NULL);", lines[0]);
        Assert.Equal("INSERT INTO \"people\" (\"name\", \"note\") VALUES ('Edsger', NULL);", lines[1]);
        Assert.Equal("('Ada', 'Grace', 'Edsger')", names.Text);
        Assert.Equal(("('中文')", 1L), (notes.Text, notes.Skipped));
    }

    [Fact]
    public async Task PastedRowsAreNewRowsInTheirOwnOrderThatOneUndoTakesBack()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);

        var read = editor.ReadPaste(new PasteSource.Text("Hopper\tnavy\nTuring\tNULL\n"), [1, 2], atCell: false);
        using var rows = Assert.IsType<PasteRead.Rows>(read).Pasted;
        var summary = editor.InsertPasted(rows);
        var overlay = editor.Overlay(page.Rows);
        var undone = editor.Undo();

        Assert.Equal((2L, 0L, false), (rows.Count, rows.Skipped, rows.AsksFirst));
        Assert.Equal(2L, summary.AddedRows);
        Assert.Equal(["Hopper", "Turing"], overlay.Drafts.Select(draft => draft[1].Text));
        Assert.Equal(PendingKind.Null, overlay.Drafts[1][2].Kind);
        Assert.Equal(0L, undone.AddedRows);
        Assert.Equal("edit.paste_changed", Assert.Throws<TableProException>(() => editor.InsertPasted(rows)).Code);
    }

    [Fact]
    public async Task CopiedCellsPasteBackByColumnNameAndKeepNull()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);
        var copy = editor.Copy(page.Rows, [0], [2, 1], GridCopyFormat.Tsv);

        // Pasted from the note column on, the cells still go to the columns they came from, Ada's NULL note a NULL.
        var read = editor.ReadPaste(new PasteSource.Cells(copy.Cells!), [2], atCell: false);
        using var rows = Assert.IsType<PasteRead.Rows>(read).Pasted;
        editor.InsertPasted(rows);
        var draft = editor.Overlay(page.Rows).Drafts.Single();

        Assert.Equal("application/x-tablepro-cells+json", GridCopy.CellsFormat);
        Assert.Equal(64L * 1024 * 1024, PasteSource.ByteLimit);
        Assert.Equal(new PendingCell(PendingKind.Value, "Ada"), draft[1]);
        Assert.Equal(PendingKind.Null, draft[2].Kind);
    }

    [Fact]
    public async Task OneValueIsTheCellsAndAValueItsColumnCannotReadNamesItsLine()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("ALTER TABLE people ADD COLUMN age INTEGER");
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);

        var one = editor.ReadPaste(new PasteSource.Text("Ada"), [1], atCell: true);
        var refused = editor.ReadPaste(new PasteSource.Text("Ada\t36\nGrace\tforty\n"), [1, 3], atCell: true);
        var wide = editor.ReadPaste(new PasteSource.Text(string.Concat(Enumerable.Repeat("x\t", 5000))), [1], atCell: false);
        var empty = editor.ReadPaste(new PasteSource.Text("\r\n"), [1], atCell: true);

        Assert.Equal(new PasteRead.Value("Ada"), one);
        Assert.Equal(new CsvRowFault(2, "age", "forty", "edit.invalid_integer"), Assert.IsType<PasteRead.Refused>(refused).Fault);
        Assert.Equal(1L, Assert.IsType<PasteRead.TooWide>(wide).Line);
        Assert.IsType<PasteRead.Empty>(empty);
    }

    private static async Task<Page> PageAsync(SqliteDatabase database, CancellationToken cancellationToken)
    {
        var page = await database.Session.ReadTablePageAsync(People, null, null, 100, cancellationToken: cancellationToken);
        var run = page.Run;
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        return new Page(run, run.GetResultSet(0) ?? throw new InvalidOperationException("The page read no set."));
    }

    private sealed class Page(QueryRun run, ResultSet rows) : IDisposable
    {
        public ResultSet Rows { get; } = rows;

        public void Dispose()
        {
            Rows.Dispose();
            run.Dispose();
        }
    }
}
