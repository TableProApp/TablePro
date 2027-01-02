namespace TablePro.Interop.Tests;

public sealed class RowReferenceTests
{
    private const string Schema = """
        CREATE TABLE parent (code TEXT NOT NULL, region INTEGER NOT NULL, PRIMARY KEY (code, region));
        CREATE TABLE child (id INTEGER PRIMARY KEY, parent_code TEXT, parent_region INTEGER,
            FOREIGN KEY (parent_code, parent_region) REFERENCES parent(code, region));
        INSERT INTO parent VALUES ('x'' OR 1=1 --', 7), ('x'' OR 1=1 --', 8), ('', 9);
        INSERT INTO child VALUES (1, 'x'' OR 1=1 --', 7), (2, 'x'' OR 1=1 --', 8), (3, NULL, 7), (4, '', 9);
        """;

    private static readonly TableName Child = new(null, "child");

    [Fact]
    public async Task ACompositeKeyLeadsToItsRowAndBackWithEveryValueBound()
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync(Schema);
        using var children = await ReadAsync(database.Session, Child, null, cancel);
        using var keys = await database.Session.ReadTableKeysAsync(Child, cancel);

        var references = keys.GetRowReferences(children, 0, "parent_code");
        var choice = Assert.Single(references.Referenced);
        Assert.Empty(references.Referencing);
        Assert.Equal(new TableName(null, "parent"), choice.Table);
        Assert.Equal(["parent_code", "parent_region"], choice.Columns);
        Assert.True(keys.GetRowReferences(children, 0, "id").IsEmpty);
        var rows = Assert.IsType<FollowedReference.Rows>(keys.Follow(children, 0, choice));
        Assert.Equal(new TableName(null, "parent"), rows.Table);
        Assert.Null(rows.Filter.RawSql);
        Assert.Equal(FilterCombinator.And, rows.Filter.Combinator);
        Assert.Equal([
            new FilterRule("code", FilterOperator.Equal, new FilterValue.One("x' OR 1=1 --")),
            new FilterRule("region", FilterOperator.Equal, new FilterValue.One("7")),
        ], rows.Filter.Rules);

        using var parent = await ReadAsync(database.Session, rows.Table, rows.Filter, cancel);
        Assert.Equal(1, parent.RowCount);
        Assert.Equal("7", parent.GetCellText(0, 1));
        using var parentKeys = await database.Session.ReadTableKeysAsync(rows.Table, cancel);
        var incoming = Assert.Single(parentKeys.GetRowReferences(parent, 0, null).Referencing);
        Assert.Equal(Child, incoming.Table);
        var back = Assert.IsType<FollowedReference.Rows>(parentKeys.Follow(parent, 0, incoming));
        using var child = await ReadAsync(database.Session, back.Table, back.Filter, cancel);
        Assert.Equal(1, child.RowCount);
        Assert.Equal("1", child.GetCellText(0, 0));
    }

    [Fact]
    public async Task ANullPartLeadsNowhereWhileAnEmptyTextAndASortedRowKeepTheirValues()
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync(Schema);
        using var children = await ReadAsync(database.Session, Child, null, cancel);
        using var keys = await database.Session.ReadTableKeysAsync(Child, cancel);

        Assert.True(keys.GetRowReferences(children, 2, null).IsEmpty);
        using var sorted = await children.SortedAsync(0, ascending: false, cancel);
        var choice = Assert.Single(keys.GetRowReferences(sorted, 0, null).Referenced);
        var rows = Assert.IsType<FollowedReference.Rows>(keys.Follow(sorted, 0, choice));
        Assert.Equal(new FilterValue.One(string.Empty), rows.Filter.Rules[0].Value);
        using var parent = await ReadAsync(database.Session, rows.Table, rows.Filter, cancel);
        Assert.Equal("9", parent.GetCellText(0, 1));
        Assert.Equal("ffi.out_of_range", Assert.Throws<TableProException>(() => keys.GetRowReferences(children, 99, null)).Code);
        Assert.Equal("ffi.out_of_range", Assert.Throws<TableProException>(() => keys.Follow(children, 2, choice)).Code);
    }

    [Fact]
    public async Task AKeyThatComparesOtherwiseIsOfferedAndRefusedNamingTheTable()
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("""
            CREATE TABLE parent (code TEXT COLLATE NOCASE PRIMARY KEY);
            CREATE TABLE child (code TEXT REFERENCES parent(code));
            INSERT INTO parent VALUES ('ABC');
            INSERT INTO child VALUES ('abc');
            """);
        var table = new TableName(null, "parent");
        using var parents = await ReadAsync(database.Session, table, null, cancel);
        using var keys = await database.Session.ReadTableKeysAsync(table, cancel);

        var choice = Assert.Single(keys.GetRowReferences(parents, 0, null).Referencing);

        Assert.Equal(
            new FollowedReference.Refused(ReferenceRefusal.ComparedOtherwise, "child"),
            keys.Follow(parents, 0, choice));
    }

    [Fact]
    public async Task ACellReadsOnlyItsStartAndABinaryCellItsFirstBytesWithItsLength()
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("""
            CREATE TABLE files (id INTEGER PRIMARY KEY, body BLOB, note TEXT);
            INSERT INTO files VALUES (1, X'89504E47', 'line one' || char(10) || 'line two'), (2, NULL, NULL);
            """);
        using var files = await ReadAsync(database.Session, new TableName(null, "files"), null, cancel);

        var first = files.GetCellBytes(0, 1, 2)!;
        Assert.Equal([0x89, 0x50], first.Bytes.ToArray());
        Assert.Equal(4, first.Length);
        Assert.Null(files.GetCellBytes(0, 2, 100));
        Assert.Null(files.GetCellBytes(1, 1, 100));
        Assert.Equal(new CellTextHead("line one\nline two", false), files.GetCellTextHead(0, 2, 100));
        Assert.Equal(new CellTextHead("line", true), files.GetCellTextHead(0, 2, 4));
        Assert.Null(files.GetCellTextHead(1, 2, 100));
        Assert.Equal("ffi.out_of_range", Assert.Throws<TableProException>(() => files.GetCellBytes(5, 1, 100)).Code);
    }

    [Fact]
    public async Task SingleColumnForeignKeyLookupListsSearchesAndExcludesNullKeys()
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("""
            CREATE TABLE departments (id INTEGER UNIQUE, name TEXT);
            CREATE TABLE employees (id INTEGER PRIMARY KEY, dept_id INTEGER REFERENCES departments(id));
            INSERT INTO departments VALUES (NULL, 'No Key'), (1, 'Engineering'), (2, 'Design');
            """);
        using var keys = await database.Session.ReadTableKeysAsync(new TableName(null, "employees"), cancel);

        var target = keys.SingleColumnTarget("dept_id");
        Assert.NotNull(target);
        Assert.Equal("departments", target.RefTable.Name);
        Assert.Equal("id", target.RefColumn);
        Assert.Null(keys.SingleColumnTarget("id"));

        var all = await database.Session.LookupForeignKeyAsync(keys, "dept_id", string.Empty, null, cancel);
        Assert.Equal(["1", "2"], all.Rows.Select(row => row.Key));
        Assert.Equal(["name"], all.ShownLabels);
        Assert.Equal(["name"], all.Columns.Select(column => column.Name));
        Assert.Equal(["Engineering", "Design"], all.Rows.Select(row => Assert.Single(row.Labels)));
        Assert.False(all.HasMore);

        var searched = await database.Session.LookupForeignKeyAsync(keys, "dept_id", "dES", null, cancel);
        Assert.Equal(["2"], searched.Rows.Select(row => row.Key));
        Assert.True(searched.TermSearched);
        Assert.False(searched.AcceptsTypedKey);

        var typed = await database.Session.LookupForeignKeyAsync(keys, "dept_id", "7", [], cancel);
        Assert.Empty(typed.Rows);
        Assert.True(typed.AcceptsTypedKey);

        var unsearchable = await database.Session.LookupForeignKeyAsync(keys, "dept_id", "Des", [], cancel);
        Assert.Empty(unsearchable.Rows);
        Assert.False(unsearchable.TermSearched);
        Assert.False(unsearchable.AcceptsTypedKey);
    }

    [Theory]
    [InlineData("number", "900", "900", true)]
    [InlineData("number", "0900", "900", true)]
    [InlineData("code", "US", "US", true)]
    [InlineData("number", "90", "1", true)]
    [InlineData("code", "Russ", "A1", true)]
    [InlineData("price", "900", "1.0", false)]
    public async Task TheRowWhoseKeyIsTheTermComesFirstHoweverManyRowsMatch(
        string column, string term, string first, bool keyChecked)
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("""
            CREATE TABLE numbers (id INTEGER PRIMARY KEY, name TEXT);
            CREATE TABLE codes (code TEXT PRIMARY KEY, name TEXT);
            CREATE TABLE prices (price REAL PRIMARY KEY, name TEXT);
            CREATE TABLE child (number REFERENCES numbers(id), code REFERENCES codes(code), price REFERENCES prices(price));
            WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60)
            INSERT INTO numbers SELECT i, 'tel 900' FROM n;
            INSERT INTO numbers VALUES (900, 'Grace');
            INSERT INTO codes SELECT 'A' || id, 'Russia, US' FROM numbers WHERE id < 61;
            INSERT INTO codes VALUES ('US', 'United States');
            INSERT INTO prices SELECT id, name FROM numbers;
            """);
        using var keys = await database.Session.ReadTableKeysAsync(new TableName(null, "child"), cancel);

        var found = await database.Session.LookupForeignKeyAsync(keys, column, term, null, cancel);

        Assert.Equal((first, keyChecked), (found.Rows[0].Key, found.KeyChecked));
    }

    // `REFERENCES a(id)` with no type keeps what it is given, and the text '5' is not the key 5.
    [Fact]
    public async Task AKeyPickedForAColumnOfNoDeclaredTypeIsSavedAsTheParentStoresIt()
    {
        var cancel = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("""
            CREATE TABLE a (id INTEGER PRIMARY KEY, name TEXT);
            CREATE TABLE codes (code TEXT PRIMARY KEY);
            CREATE TABLE b (id INTEGER PRIMARY KEY, a_id REFERENCES a(id), code REFERENCES codes(code));
            INSERT INTO a VALUES (5, 'Ada');
            INSERT INTO codes VALUES ('7');
            INSERT INTO b VALUES (1, NULL, 7), (2, NULL, NULL);
            CREATE VIEW kept AS SELECT typeof(a_id) || ':' || a_id AS a_id, typeof(code) AS code FROM b ORDER BY id;
            """);
        var child = new TableName(null, "b");
        using var keys = await database.Session.ReadTableKeysAsync(child, cancel);
        using var editor = await database.Session.OpenTableEditorAsync(child, refresh: false, cancel);
        using var page = await ReadAsync(database.Session, child, null, cancel);
        var number = Assert.Single(
            (await database.Session.LookupForeignKeyAsync(keys, "a_id", "ada", null, cancel)).Rows);
        var text = Assert.Single(
            (await database.Session.LookupForeignKeyAsync(keys, "code", string.Empty, null, cancel)).Rows);
        var typed = await database.Session.LookupForeignKeyAsync(keys, "a_id", "9", null, cancel);

        editor.SetCell(page, 0, 1, new CellEdit.Stored(number.Key, number.Storage));
        editor.SetCell(page, 0, 2, new CellEdit.Stored(text.Key, text.Storage));
        editor.SetCell(page, 1, 1, new CellEdit.Stored("9", typed.TypedKeyStorage));
        editor.InsertRow();
        editor.SetCell(page, 2, 1, new CellEdit.Stored(number.Key, number.Storage));
        var added = editor.Overlay(page).Drafts[0][1];
        await database.ExecuteAsync("INSERT INTO a VALUES (9, 'Grace')");
        var outcome = await editor.SaveAsync(page, confirmed: false, cancel);
        using var kept = await ReadAsync(database.Session, new TableName(null, "kept"), null, cancel);

        Assert.Equal(new PendingCell(PendingKind.Value, "5", Storage: StorageClass.Integer), added);
        Assert.Equal(new RowSaveOutcome.Saved(3), outcome);
        Assert.Equal(
            ["integer:5", "integer:9", "integer:5"], Enumerable.Range(0, 3).Select(row => kept.GetCellText(row, 0)));
        Assert.Equal("text", kept.GetCellText(0, 1));
    }

    private static async Task<ResultSet> ReadAsync(
        DatabaseSession session, TableName table, TableFilter? filter, CancellationToken cancel)
    {
        var page = await session.ReadTablePageAsync(table, null, filter, 100, cancellationToken: cancel);
        using var run = page.Run;
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        return Assert.IsType<ResultSet>(run.GetResultSet(0));
    }
}
