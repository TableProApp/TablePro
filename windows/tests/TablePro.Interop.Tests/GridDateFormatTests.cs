namespace TablePro.Interop.Tests;

// DuckDB types its dates in process, where SQLite holds them as text, so a real file shows the core's layouts.
public sealed class GridDateFormatTests : IAsyncDisposable
{
    private const string Dates =
        "SELECT day, stamp, note FROM (VALUES " +
        "(1, DATE '2024-12-31', TIMESTAMP '2024-12-31 23:59:58', '2024-12-31'), " +
        "(2, NULL, TIMESTAMP '2025-01-02 08:05:00', '31/12/2024')) AS t(id, day, stamp, note) ORDER BY id";

    private static readonly PendingOverlay NoEdits = new([], [], [], []);

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-dates-").FullName;
    private readonly TableProCore _core = TableProCore.Create(new HostConfiguration("test"), new MemorySecretStore());
    private DatabaseSession? _session;
    private QueryEditor? _editor;

    public async ValueTask DisposeAsync()
    {
        if (_editor is not null)
        {
            await _editor.DisposeAsync();
        }
        if (_session is not null)
        {
            await _session.DisposeAsync();
        }
        _core.Dispose();
        try
        {
            Directory.Delete(_directory, recursive: true);
        }
        catch (IOException)
        {
            // The database closes on the core's own threads, which can still hold it here on Windows.
        }
    }

    private async Task<(QueryRun Run, ResultSet Set)> ReadAsync()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        _session = await _core.OpenFileAsync(
            new FileOpenOptions(Path.Combine(_directory, "dates.duckdb"), "duckdb", Create: true), cancellationToken);
        _editor = await _session.OpenEditorAsync(cancellationToken);
        var run = _editor.Run(Dates, cancellationToken: cancellationToken);
        var outcome = await run.Completion;
        Assert.True(outcome is QueryOutcome.Completed, outcome.ToString());
        return (run, run.GetResultSet(0) ?? throw new InvalidOperationException("The run held no set."));
    }

    private static List<string?> Texts(ResultWindow window)
    {
        var texts = new List<string?>();
        for (var row = 0; row < window.RowCount; row++)
        {
            for (var column = 0; column < window.ColumnCount; column++)
            {
                texts.Add(window.GetText(row, column));
            }
        }
        return texts;
    }

    private static List<FoundCell> All(GridFind find) =>
        [.. Enumerable.Range(0, (int)find.Count).Select(index => find.Get(index) ?? throw new InvalidOperationException())];

    [Fact]
    public async Task AWindowLaysOutDatesAsAskedAndTheValueItselfStaysIso()
    {
        var (run, set) = await ReadAsync();
        using var _ = run;
        using var __ = set;
        using var cursor = set.OpenCursor();

        var iso = Texts(cursor.Fetch(0, 2, 0, 3, 100));
        var european = cursor.Fetch(0, 2, 0, 3, 100, dateFormat: GridDateFormat.EuShort);
        var europeanTexts = Texts(european);
        var kinds = (european.GetKind(0, 0), european.GetKind(0, 1));
        var american = Texts(cursor.Fetch(0, 2, 0, 3, 100, dateFormat: GridDateFormat.UsLong));
        var again = Texts(cursor.Fetch(0, 2, 0, 3, 100));

        Assert.Equal(["2024-12-31", "2024-12-31 23:59:58", "2024-12-31", null, "2025-01-02 08:05:00", "31/12/2024"], iso);
        Assert.Equal(["31/12/2024", "31/12/2024", "2024-12-31", null, "02/01/2025", "31/12/2024"], europeanTexts);
        Assert.Equal((ValueKind.Date, ValueKind.Timestamp), kinds);
        Assert.Equal(
            ["12/31/2024", "12/31/2024 11:59:58 PM", "2024-12-31", null, "01/02/2025 08:05:00 AM", "31/12/2024"],
            american);
        Assert.Equal(iso, again);
        Assert.Equal("2024-12-31 23:59:58", set.GetCellText(0, 1));
    }

    [Fact]
    public async Task FindMatchesADateAsTheGridShowsIt()
    {
        var (run, set) = await ReadAsync();
        using var _ = run;
        using var __ = set;
        var cancellationToken = TestContext.Current.CancellationToken;

        using var european = await set.FindAsync("31/12", [0, 1, 2], NoEdits, GridDateFormat.EuShort, cancellationToken);
        using var iso = await set.FindAsync("31/12", [0, 1, 2], NoEdits, cancellationToken);
        using var typed = await set.FindAsync("2024-12", [0, 1, 2], NoEdits, GridDateFormat.EuShort, cancellationToken);

        Assert.Equal([new FoundCell(0, 0), new FoundCell(0, 1), new FoundCell(1, 2)], All(european));
        Assert.Equal([new FoundCell(1, 2)], All(iso));
        Assert.Equal([new FoundCell(0, 2)], All(typed));
    }
}
