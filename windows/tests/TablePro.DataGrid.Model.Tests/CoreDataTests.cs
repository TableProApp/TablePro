using TablePro.Interop;

namespace TablePro.DataGrid.Model.Tests;

// Against the real core and a real SQLite file, as the grid reads it.
[Trait("Needs", "Core")]
public sealed class CoreDataTests
{
    private const string Values =
        "SELECT 1 AS id, 'Ada' AS name, NULL AS note " +
        "UNION ALL SELECT 2, 'Grace', 'line one' || char(10) || 'line two' " +
        "UNION ALL SELECT 3, 'Zoë 👋', '中文' " +
        "UNION ALL SELECT 4, 'مرحبا بالعالم', printf('%.600c', 'x') " +
        "UNION ALL SELECT 5, 'tab' || char(9) || 'and \"quote\"', 'plain'";

    [Fact]
    public async Task CellsReadBackWithNullCutRightToLeftAndLossyMarks()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var data = await database.QueryAsync(Values);

        Assert.Equal(5, data.Data.RowCount);
        Assert.Equal(3, data.Data.ColumnCount);
        Assert.Equal("note", data.Data.GetColumnName(2));
        using var cache = new CellCache(data.Data.OpenReader());

        Assert.True(cache.Get(0, 2, 64).IsNull);
        Assert.Equal("Zoë 👋", cache.Get(2, 1, 64).Text.ToString());
        var shown = cache.Get(1, 2, 64);
        Assert.Equal("line one line two", shown.Text.ToString());
        Assert.Equal(CellState.Lossy, shown.State);
        var arabic = cache.Get(3, 1, 64);
        Assert.True(arabic.IsRightToLeft);
        var cut = cache.Get(3, 2, 64);
        Assert.True(cut.IsTruncated);
        Assert.Equal(65, cut.Text.Length);
        Assert.Equal(CellState.None, cache.Get(0, 0, 64).State);
    }

    [Fact]
    public async Task ACopyHasTheWholeValuesBack()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var data = await database.QueryAsync(Values);
        using var reader = data.Data.OpenReader();

        var tsv = GridCopy.Tsv(reader, new CellRange(0, 0, 4, 2), TestContext.Current.CancellationToken);

        var lines = tsv.Split("\r\n");
        Assert.Equal("1\tAda\t", lines[0]);
        Assert.Equal("2\tGrace\t\"line one\nline two\"", lines[1]);
        Assert.Equal("3\tZoë 👋\t中文", lines[2]);
        Assert.Equal($"4\tمرحبا بالعالم\t{new string('x', 600)}", lines[3]);
        Assert.Equal("5\t\"tab\tand \"\"quote\"\"\"\tplain", lines[4]);
        Assert.Equal("", lines[5]);
    }

    [Fact]
    public async Task AReaderThatKeepsLineBreaksReadsEachAsOneNewlineAndCopiesTheValuesOwn()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var data = await database.QueryAsync(
            "SELECT 'one' || char(13) || char(10) || 'two' AS note, 'tab' || char(9) || 'here' AS name, 'word' AS plain "
            + "UNION ALL SELECT 'first' || char(8232) || 'second' || char(10), 'two words', printf('%.600c', 'x')");
        using var cache = new CellCache(data.Data.OpenReader());

        Assert.Equal("one  two", cache.Get(0, 0, 64).Text.ToString());
        Assert.Equal("first second ", cache.Get(1, 0, 64).Text.ToString());

        cache.KeepsLineBreaks = true;

        var crlf = cache.Get(0, 0, 64);
        Assert.Equal("one\ntwo", crlf.Text.ToString());
        Assert.Equal(CellState.Lossy, crlf.State);
        Assert.Equal("first\nsecond", cache.Get(1, 0, 64).Text.ToString());
        Assert.Equal("tab here", cache.Get(0, 1, 64).Text.ToString());
        Assert.Equal(CellState.Lossy, cache.Get(1, 1, 64).State);
        Assert.Equal(CellState.None, cache.Get(0, 2, 64).State);
        Assert.True(cache.Get(1, 2, 64).IsTruncated);

        using var reader = data.Data.OpenReader();
        reader.KeepsLineBreaks = true;
        var tsv = GridCopy.Tsv(reader, new CellRange(0, 0, 0, 1), TestContext.Current.CancellationToken);
        Assert.Equal("\"one\r\ntwo\"\t\"tab\there\"\r\n", tsv);
    }

    // DuckDB hands an editor run a TIMETZ as the time alone, which the driver cannot read back.
    [Fact]
    public async Task AValueTheDriverCouldNotReadKeepsItsTypeAndCopiesAsNothing()
    {
        await using var database = await CoreDatabase.CreateAsync("grid.duckdb");
        using var data = await database.QueryAsync("SELECT 1 AS id, TIMETZ '12:30:00+05:30' AS at");
        using var cache = new CellCache(data.Data.OpenReader());
        using var reader = data.Data.OpenReader();

        var cell = cache.Get(0, 1, 64);
        var tsv = GridCopy.Tsv(reader, new CellRange(0, 0, 0, 1), TestContext.Current.CancellationToken);

        Assert.Equal("TIME WITH TIME ZONE", cell.Text.ToString());
        Assert.Equal(CellState.Unreadable, cell.State);
        Assert.Equal("1\t\r\n", tsv);
    }

    // A block read in one layout cannot serve another; a pending value shows as typed and a copy keeps ISO.
    [Fact]
    public async Task ACacheShowsDatesInTheGridsLayoutAndACopyKeepsTheIsoText()
    {
        await using var database = await CoreDatabase.CreateAsync("grid.duckdb");
        using var data = await database.QueryAsync(
            "SELECT DATE '2024-12-31' AS day, TIMESTAMP '2024-12-31 23:59:58' AS at, '2024-12-31' AS note");
        var pending = new Dictionary<(int Row, int Column), PendingCell>
        {
            [(0, 0)] = new(PendingKind.Value, "2025-01-02"),
        };
        var edited = new EditedGridData(data.Data, new GridEdits(pending, new HashSet<int>(), []));
        using var cache = new CellCache(data.Data.OpenReader());
        using var editedCache = new CellCache(edited.OpenReader()) { DateFormat = GridDateFormat.EuShort };
        using var reader = data.Data.OpenReader();
        using var copying = data.Data.OpenReader();
        reader.DateFormat = GridDateFormat.UsLong;

        var iso = cache.Get(0, 1, 64).Text.ToString();
        cache.DateFormat = GridDateFormat.UsLong;
        var dropped = cache.BlockCount;
        var tsv = GridCopy.Tsv(copying, new CellRange(0, 0, 0, 2), TestContext.Current.CancellationToken);

        Assert.Equal("2024-12-31 23:59:58", iso);
        Assert.Equal(0, dropped);
        Assert.Equal("12/31/2024", cache.Get(0, 0, 64).Text.ToString());
        Assert.Equal("12/31/2024 11:59:58 PM", cache.Get(0, 1, 64).Text.ToString());
        Assert.Equal("2024-12-31", cache.Get(0, 2, 64).Text.ToString());
        Assert.Equal("2025-01-02", editedCache.Get(0, 0, 64).Text.ToString());
        Assert.Equal("31/12/2024", editedCache.Get(0, 1, 64).Text.ToString());
        Assert.Equal("2024-12-31\t2024-12-31 23:59:58\t2024-12-31\r\n", tsv);
        Assert.Equal("2024-12-31 23:59:58", reader.ReadWhole(0, 1));
    }

    // The grid's fetch path over the real core allocates nothing once its blocks are loaded.
    [Fact]
    public async Task ScrollingAMillionRowsAllocatesNothingOnceTheCacheIsFull()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var data = await database.QueryAsync(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 1000000) " +
            "SELECT x, 'row ' || x, x * 0.5, CASE WHEN x % 5 = 0 THEN NULL ELSE 'Nguyễn ' || x END FROM c",
            rowLimit: 1_000_000);
        Assert.Equal(1_000_000, data.Data.RowCount);
        using var cache = new CellCache(data.Data.OpenReader(), capacity: 64);
        var random = new Random(11);
        void Scroll(int steps)
        {
            for (var step = 0; step < steps; step++)
            {
                var top = random.Next(0, 999_970);
                for (var row = top; row < top + 26; row++)
                {
                    for (var column = 0; column < 4; column++)
                    {
                        _ = cache.Get(row, column, 256).Text.Length;
                    }
                }
            }
        }
        Scroll(200);
        Assert.Equal("row 500001", cache.Get(500_000, 1, 256).Text.ToString());
        var before = GC.GetAllocatedBytesForCurrentThread();
        Scroll(200);
        Assert.Equal(0, GC.GetAllocatedBytesForCurrentThread() - before);
    }
}

internal sealed class CoreDatabase : IAsyncDisposable
{
    private readonly string _directory;
    private readonly TableProCore _core;
    private readonly DatabaseSession _session;
    private readonly QueryEditor _editor;

    private CoreDatabase(string directory, TableProCore core, DatabaseSession session, QueryEditor editor)
    {
        _directory = directory;
        _core = core;
        _session = session;
        _editor = editor;
    }

    public static async Task<CoreDatabase> CreateAsync(string file = "grid.sqlite")
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-grid-").FullName;
        var core = TableProCore.Create(new HostConfiguration("test"), new NoSecrets());
        var session = await core.OpenFileAsync(new FileOpenOptions(Path.Combine(directory, file), Create: true));
        var editor = await session.OpenEditorAsync();
        return new CoreDatabase(directory, core, session, editor);
    }

    public async Task<QueryResult> QueryAsync(string sql, long rowLimit = 10_000)
    {
        var run = _editor.Run(sql, new QueryOptions(RowLimit: rowLimit), TestContext.Current.CancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        var set = run.GetResultSet(0)!;
        return new QueryResult(run, set, new ResultSetData(set, set.GetColumns()));
    }

    public async ValueTask DisposeAsync()
    {
        await _editor.DisposeAsync();
        await _session.DisposeAsync();
        _core.Dispose();
        try
        {
            Directory.Delete(_directory, recursive: true);
        }
        catch (IOException)
        {
            // A DuckDB file closes on the core's own threads, which can still hold it here on Windows.
        }
    }

    private sealed class NoSecrets : ISecretStore
    {
        public string? Load(Guid connectionId, SecretKind kind) => null;

        public void Store(Guid connectionId, SecretKind kind, string secret, string label)
        {
        }

        public void Relabel(Guid connectionId, SecretKind kind, string label)
        {
        }

        public void Delete(Guid connectionId, SecretKind kind)
        {
        }

        public void DeleteConnection(Guid connectionId)
        {
        }

        public SecretDeletion DeleteProfile(Guid profileId, ProfileKind kind) => SecretDeletion.Deleted;

        public string? LoadItem(SecretItem item) => null;

        public void StoreItem(SecretItem item, string secret)
        {
        }

        public void DeleteItem(SecretItem item)
        {
        }
    }
}

internal sealed class QueryResult(QueryRun run, ResultSet set, ResultSetData data) : IDisposable
{
    public ResultSetData Data { get; } = data;

    public ResultSet Set { get; } = set;

    public void Dispose()
    {
        Set.Dispose();
        run.Dispose();
    }
}
