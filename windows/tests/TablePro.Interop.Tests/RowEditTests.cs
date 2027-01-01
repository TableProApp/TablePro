namespace TablePro.Interop.Tests;

public sealed class RowEditTests
{
    private static readonly TableName People = new(null, "people");

    [Fact]
    public async Task AnUpdateAnInsertAndADeleteSaveAndTheTableReadsThemBack()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);

        editor.SetCell(page.Rows, 0, 2, new CellEdit.Text("first"));
        editor.InsertRow();
        // The draft sits after the three data rows; its key and note are left to the server, its name typed.
        editor.SetCell(page.Rows, 3, 1, new CellEdit.Text("Edsger"));
        editor.DeleteRows(page.Rows, [1]);
        var preview = editor.Preview();
        var outcome = await editor.SaveAsync(page.Rows, confirmed: false, cancellationToken);
        var names = await ReadAsync(database, "SELECT name || ':' || coalesce(note, 'NULL') FROM people ORDER BY id", cancellationToken);

        Assert.Equal(SaveGate.Run, preview.Gate);
        Assert.Equal(3, preview.Statements.Count);
        Assert.Equal(["'first'", "1"], preview.Statements[0].Values);
        Assert.StartsWith("INSERT", preview.Statements[1].Sql, StringComparison.Ordinal);
        Assert.StartsWith("DELETE", preview.Statements[2].Sql, StringComparison.Ordinal);
        Assert.Equal(["2"], preview.Statements[2].Values);
        Assert.Equal(new RowSaveOutcome.Saved(3), outcome);
        Assert.Equal(["Ada:first", "Zoë 👋:中文", "Edsger:NULL"], names);
    }

    [Fact]
    public async Task TheEditorStartsFromTheWholeValueAndANewRowFromTheServersValues()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);

        var note = editor.GetEditStart(page.Rows, 1, 2);
        var none = editor.GetEditStart(page.Rows, 0, 2);

        Assert.Null(editor.Lock);
        Assert.Equal(new EditStart.Editable("line one\nline two", false), note);
        Assert.Equal(new EditStart.Editable(string.Empty, true), none);
        Assert.Equal([CellEdit.ServerDefault.Instance, CellEdit.Null.Instance, CellEdit.Null.Instance], editor.Columns.Select(column => column.NewRow));
        Assert.True(editor.Columns[0].PrimaryKey);
        Assert.False(editor.Columns[0].Editable);
        Assert.True(editor.Columns[1].TakesEmpty);
        Assert.Null(editor.LockFor(page.Rows));
    }

    [Fact]
    public async Task TextTheColumnCannotHoldIsRefusedWithItsCode()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("ALTER TABLE people ADD COLUMN age INTEGER");
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);

        var number = editor.Check(3, new CellEdit.Text("one"), newRow: false);
        var required = editor.Check(1, CellEdit.Null.Instance, newRow: false);
        var key = editor.Check(0, new CellEdit.Text("7"), newRow: false);
        var fine = editor.Check(3, new CellEdit.Text("7"), newRow: false);

        Assert.Equal("edit.invalid_integer", number?.Code);
        Assert.Equal("edit.required", required?.Code);
        Assert.Equal("edit.not_editable", key?.Code);
        Assert.Null(fine);
    }

    [Fact]
    public async Task ACellEditedBackToItsValueSavesNothing()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);

        editor.SetCell(page.Rows, 2, 1, new CellEdit.Text("changed"));
        editor.SetCell(page.Rows, 2, 1, new CellEdit.Text("Zoë 👋"));
        var preview = editor.Preview();

        Assert.True(preview.IsEmpty);
        Assert.Empty(preview.Statements);
        Assert.Equal(0, editor.Pending.PendingCount);
    }

    [Fact]
    public async Task ARowThatChangedUnderTheSaveRollsBackAndNamesItsRow()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var editor = await database.Session.OpenTableEditorAsync(People, refresh: false, cancellationToken);
        using var page = await PageAsync(database, cancellationToken);
        await database.ExecuteAsync("DELETE FROM people WHERE id = 3");

        editor.SetCell(page.Rows, 0, 2, new CellEdit.Text("kept back"));
        editor.SetCell(page.Rows, 2, 2, new CellEdit.Text("gone"));
        var outcome = await editor.SaveAsync(page.Rows, confirmed: false, cancellationToken);
        var notes = await ReadAsync(database, "SELECT coalesce(note, 'NULL') FROM people WHERE id = 1", cancellationToken);

        var rolledBack = Assert.IsType<RowSaveOutcome.RolledBack>(outcome);
        Assert.Equal("driver.row_guard_failed", rolledBack.Error.Code);
        Assert.Equal(2, rolledBack.Row);
        Assert.Equal(["NULL"], notes);
    }

    [Fact]
    public async Task AReadOnlyFileLocksEveryRowAndATableWithNoKeyToo()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE notes (body TEXT)");
        using var notes = await database.Session.OpenTableEditorAsync(new TableName(null, "notes"), refresh: false, cancellationToken);
        await using var readOnly = await database.Core.OpenFileAsync(new FileOpenOptions(database.Path, ReadOnly: true), cancellationToken);
        using var locked = await readOnly.OpenTableEditorAsync(People, refresh: false, cancellationToken);

        Assert.Equal(EditLock.NoPrimaryKey, notes.Lock);
        Assert.Equal(EditLock.ReadOnlyConnection, locked.Lock);
    }

    // A relaunch puts a duplicate back as a new row and its saved cells, as SavedEdits keeps them from the overlay.
    [Fact]
    public async Task ADuplicatedFloatInAColumnOfNoDeclaredTypeIsPutBackAsAReal()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE loose (id INTEGER PRIMARY KEY, v)");
        await database.ExecuteAsync("INSERT INTO loose VALUES (1, 1.5)");
        var loose = new TableName(null, "loose");
        PendingCell copied;
        using (var editor = await database.Session.OpenTableEditorAsync(loose, refresh: false, cancellationToken))
        using (var page = await PageAsync(database, loose, cancellationToken))
        {
            editor.DuplicateRows(page.Rows, [0]);
            copied = editor.Overlay(page.Rows).Drafts[0][1];
        }

        using var restoring = await database.Session.OpenTableEditorAsync(loose, refresh: false, cancellationToken);
        using var fresh = await PageAsync(database, loose, cancellationToken);
        restoring.InsertRow();
        restoring.SetCell(fresh.Rows, 1, 1, new CellEdit.Float(copied.Text));
        var outcome = await restoring.SaveAsync(fresh.Rows, confirmed: false, cancellationToken);
        var stored = await ReadAsync(database, "SELECT typeof(v) || ':' || v FROM loose WHERE id > 1", cancellationToken);

        Assert.Equal(new PendingCell(PendingKind.Value, "1.5", Float: true), copied);
        Assert.Equal(new RowSaveOutcome.Saved(1), outcome);
        Assert.Equal(["real:1.5"], stored);
    }

    // SQLite keeps a boolean as 1 or 0; over text in a sampled MongoDB field the core's own test covers it.
    [Fact]
    public async Task AToggleIsSavedAsABooleanOverText()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE flags (id INTEGER PRIMARY KEY, active BOOLEAN)");
        await database.ExecuteAsync("INSERT INTO flags VALUES (1, 'yes')");
        var flags = new TableName(null, "flags");
        using var editor = await database.Session.OpenTableEditorAsync(flags, refresh: false, cancellationToken);
        using var page = await PageAsync(database, flags, cancellationToken);

        editor.SetCell(page.Rows, 0, 1, new CellEdit.Toggle(false));
        var outcome = await editor.SaveAsync(page.Rows, confirmed: false, cancellationToken);
        var stored = await ReadAsync(database, "SELECT typeof(active) || ':' || active FROM flags", cancellationToken);

        Assert.Equal(new RowSaveOutcome.Saved(1), outcome);
        Assert.Equal(["integer:0"], stored);
    }

    [Fact]
    public async Task BinaryCellsUpdateInsertEmptyBlobAndRefuseWrongColumns()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE blobs (id INTEGER PRIMARY KEY, label TEXT, body BLOB)");
        await database.ExecuteAsync("INSERT INTO blobs VALUES (1, 'one', x'0102'), (2, 'two', x'0304'), (3, 'three', x'0506')");
        var blobs = new TableName(null, "blobs");
        using var editor = await database.Session.OpenTableEditorAsync(blobs, refresh: false, cancellationToken);
        using var page = await PageAsync(database, blobs, cancellationToken);

        Assert.False(editor.Columns[1].TakesBytes);
        Assert.True(editor.Columns[2].TakesBytes);
        Assert.False(editor.Columns[2].Editable);
        Assert.Equal("edit.not_editable", editor.Check(1, new CellEdit.Bytes(new byte[] { 0xaa }), newRow: false)?.Code);
        Assert.Equal("edit.not_editable", editor.Check(2, new CellEdit.Text("0xaa"), newRow: false)?.Code);

        editor.SetCell(page.Rows, 0, 2, new CellEdit.Bytes(new byte[] { 0xde, 0xad }));
        editor.SetCell(page.Rows, 1, 2, new CellEdit.Bytes(Array.Empty<byte>()));
        editor.SetCell(page.Rows, 2, 2, CellEdit.Null.Instance);
        editor.InsertRow();
        editor.SetCell(page.Rows, 3, 1, new CellEdit.Text("four"));
        editor.SetCell(page.Rows, 3, 2, new CellEdit.Bytes(new byte[] { 0xca, 0xfe }));
        var pending = editor.Overlay(page.Rows);
        Assert.Equal(2, pending.Cells.Single(cell => cell.Row == 0 && cell.Column == 2).Cell.ByteLength);
        Assert.Equal(new byte[] { 0xde }, editor.GetPendingBytes(page.Rows, 0, 2, 1)!.Bytes.ToArray());
        Assert.Equal(2, editor.GetPendingBytes(page.Rows, 3, 2, 0)!.Length);
        Assert.Null(editor.GetPendingBytes(page.Rows, 2, 2, 1));
        Assert.Equal("0xdead", pending.Cells.Single(cell => cell.Row == 0 && cell.Column == 2).Cell.Text);
        Assert.Equal("0x", pending.Cells.Single(cell => cell.Row == 1 && cell.Column == 2).Cell.Text);

        var outcome = await editor.SaveAsync(page.Rows, confirmed: false, cancellationToken);
        var stored = await ReadAsync(database, "SELECT typeof(body) || ':' || coalesce(hex(body), '') FROM blobs ORDER BY id", cancellationToken);

        Assert.Equal(new RowSaveOutcome.Saved(4), outcome);
        // Empty 0-byte blob must stay non-NULL ('blob:'), never 'null:'.
        Assert.Equal(["blob:DEAD", "blob:", "null:", "blob:CAFE"], stored);
    }

    [Fact]
    public async Task ADuplicatedRowsBlobIsShownByItsStartAndCopiedAndReadWhole()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE blobs (id INTEGER PRIMARY KEY, body BLOB)");
        await database.ExecuteAsync("INSERT INTO blobs VALUES (1, randomblob(100))");
        var blobs = new TableName(null, "blobs");
        using var editor = await database.Session.OpenTableEditorAsync(blobs, refresh: false, cancellationToken);
        using var page = await PageAsync(database, blobs, cancellationToken);
        var stored = page.Rows.GetCellBytes(0, 1, 100)!.Bytes.ToArray();
        var hex = "0x" + Convert.ToHexStringLower(stored);

        editor.DuplicateRows(page.Rows, [0]);

        var copied = editor.Overlay(page.Rows).Drafts[0][1];
        Assert.Equal(100, copied.ByteLength);
        Assert.Equal(hex[..130], copied.Text);
        Assert.Equal(stored, editor.GetPendingBytes(page.Rows, 1, 1, 100)!.Bytes.ToArray());
        Assert.Contains(hex, editor.Copy(page.Rows, [1], [1], GridCopyFormat.Csv).Text, StringComparison.OrdinalIgnoreCase);
    }

    private static Task<Page> PageAsync(SqliteDatabase database, CancellationToken cancellationToken) =>
        PageAsync(database, People, cancellationToken);

    private static async Task<Page> PageAsync(SqliteDatabase database, TableName table, CancellationToken cancellationToken)
    {
        var page = await database.Session.ReadTablePageAsync(table, null, null, 100, cancellationToken: cancellationToken);
        var run = page.Run;
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        return new Page(run, run.GetResultSet(0) ?? throw new InvalidOperationException("The page read no set."));
    }

    private static async Task<List<string?>> ReadAsync(SqliteDatabase database, string sql, CancellationToken cancellationToken)
    {
        using var run = database.Editor.Run(sql, cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("The read held no set.");
        return [.. Enumerable.Range(0, (int)set.RowCount).Select(row => set.GetCellText(row, 0))];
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

    [Fact]
    public async Task AColumnSaysWhatItHoldsAndAnEnumNamesItsLabels()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var directory = Directory.CreateTempSubdirectory("tablepro-interop-").FullName;
        try
        {
            using var core = TableProCore.Create(new HostConfiguration("test"), new MemorySecretStore());
            await using var session = await core.OpenFileAsync(
                new FileOpenOptions(Path.Combine(directory, "moods.duckdb"), "duckdb", Create: true), cancellationToken);
            await using (var editor = await session.OpenEditorAsync(cancellationToken))
            {
                foreach (var sql in new[]
                {
                    "CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy')",
                    "CREATE TABLE days (id INTEGER PRIMARY KEY, feeling mood, done BOOLEAN, happened DATE, logged TIMESTAMP)",
                })
                {
                    using var run = editor.Run(sql, cancellationToken: cancellationToken);
                    Assert.IsType<QueryOutcome.Completed>(await run.Completion);
                }
            }

            using var tableEditor = await session.OpenTableEditorAsync(new TableName(null, "days"), refresh: false, cancellationToken);
            var columns = tableEditor.Columns;

            Assert.Equal(
                [ValueKind.Integer, ValueKind.Text, ValueKind.Bool, ValueKind.Date, ValueKind.Timestamp],
                columns.Select(column => column.Kind));
            Assert.Equal(["sad", "ok", "happy"], columns[1].Labels);
            Assert.False(columns[1].Multiple);
            Assert.All(columns.Where(column => column.Name != "feeling"), column => Assert.Empty(column.Labels));
            Assert.All(columns, column => Assert.False(column.NeedsOffset));
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }
}
