using System.Buffers.Text;
using System.Diagnostics;
using System.Globalization;
using System.Text;

namespace TablePro.Interop.Tests;

// The core's large_table case through the interop, with the Windows bounds of docs/decisions/0058.
[Collection(Timing.Name)]
public sealed class LargeTableTests(ITestOutputHelper output)
{
    private const int Rows = 1_000_000;
    private const int LabelWidth = 100;
    private const int PageSize = 1_000;
    private const long MemoryLimit = 64L * 1024 * 1024;

    private static readonly TableName Million = new(null, "million");
    private static readonly TimeSpan FillLimit = TimeSpan.FromSeconds(120);
    private static readonly TimeSpan WalkLimit = TimeSpan.FromSeconds(240);
    private static readonly TimeSpan PageLimit = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan ExportLimit = TimeSpan.FromSeconds(90);

    [Fact]
    public async Task AMillionRowSqliteTablePagesToItsEndAndExportsWithinBounds()
    {
        Assert.SkipUnless(OperatingSystem.IsWindows(), "The paging and working-set bounds are Windows bounds.");
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var session = database.Session;
        var directory = Path.GetDirectoryName(database.Path)!;

        var filled = Stopwatch.StartNew();
        await WithinAsync(FillLimit, "the fill", token => FillAsync(database.Editor, Million.Name, Rows, token), cancellationToken);
        filled.Stop();
        Assert.Equal(Rows, await session.CountRowsAsync(Million, cancellationToken: cancellationToken));

        // A small table's page and export load the code the timed steps run, so the million rows are first read in them.
        await FillAsync(database.Editor, "warm", PageSize, cancellationToken);
        await ReadPageAsync(session, new TableName(null, "warm"), 0, cancellationToken);
        var warm = Path.Combine(directory, "warm.csv");
        Assert.Equal(PageSize, await WithinAsync(
            ExportLimit,
            "the warm-up export",
            token => ExportAsync(session, new TableName(null, "warm"), warm, token),
            cancellationToken));
        File.Delete(warm);

        var pageTimes = new double[Rows / PageSize];
        TimeSpan walk;
        long pagingGrowth;
        using (var peak = ResidentPeak.Start())
        {
            var walked = Stopwatch.StartNew();
            await WithinAsync(WalkLimit, "the walk", async token =>
            {
                for (var page = 0; page < pageTimes.Length; page++)
                {
                    var offset = (long)page * PageSize;
                    var elapsed = await WithinAsync(
                        PageLimit,
                        $"the page at offset {offset:N0}",
                        pageToken => ReadPageAsync(session, Million, offset, pageToken),
                        token);
                    pageTimes[page] = elapsed.TotalMilliseconds;
                    peak.Touch();
                }

                return pageTimes.Length;
            }, cancellationToken);
            walk = walked.Elapsed;
            pagingGrowth = peak.Growth();
        }

        Assert.True(pagingGrowth <= MemoryLimit, $"paging raised the working set by {Mebibytes(pagingGrowth):F1} MiB");

        // A jump straight to the end, as the pager's Last does.
        var lastPage = await WithinAsync(
            PageLimit,
            "the last page",
            token => ReadPageAsync(session, Million, Rows - PageSize, token),
            cancellationToken);

        var exportPath = Path.Combine(directory, "million.csv");
        long exported;
        TimeSpan export;
        long exportGrowth;
        using (var peak = ResidentPeak.Start())
        {
            var exporting = Stopwatch.StartNew();
            exported = await WithinAsync(
                ExportLimit,
                "the export",
                token => ExportAsync(session, Million, exportPath, token),
                cancellationToken);
            export = exporting.Elapsed;
            exportGrowth = peak.Growth();
        }

        Assert.Equal(Rows, exported);
        Assert.True(exportGrowth <= MemoryLimit, $"the export raised the working set by {Mebibytes(exportGrowth):F1} MiB");
        CheckExport(exportPath);

        var sorted = pageTimes.Order().ToArray();
        output.WriteLine(string.Create(
            CultureInfo.InvariantCulture,
            $"fill {filled.Elapsed.TotalSeconds:F2} s; walk {pageTimes.Length:N0} pages in {walk.TotalSeconds:F2} s, " +
            $"p50 {sorted[sorted.Length / 2]:F1} ms, p95 {sorted[sorted.Length * 95 / 100]:F1} ms, max {sorted[^1]:F1} ms, " +
            $"first 100 {pageTimes[..100].Average():F1} ms, last 100 {pageTimes[^100..].Average():F1} ms; " +
            $"last page {lastPage.TotalMilliseconds:F1} ms; paging growth {Mebibytes(pagingGrowth):F1} MiB; " +
            $"export {export.TotalSeconds:F2} s, {new FileInfo(exportPath).Length:N0} bytes, growth {Mebibytes(exportGrowth):F1} MiB"));
    }

    private static async Task<int> FillAsync(QueryEditor editor, string table, int rows, CancellationToken token)
    {
        await ExecuteAsync(editor, $"CREATE TABLE {table} (id INTEGER PRIMARY KEY, label TEXT NOT NULL)", token);
        await ExecuteAsync(
            editor,
            string.Create(
                CultureInfo.InvariantCulture,
                $"WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows}) " +
                $"INSERT INTO {table} (id, label) SELECT i, printf('%0{LabelWidth}d', i) FROM n"),
            token);
        return rows;
    }

    private static async Task ExecuteAsync(QueryEditor editor, string sql, CancellationToken token)
    {
        using var run = editor.Run(sql, cancellationToken: token);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
    }

    private static Task<long> ExportAsync(DatabaseSession session, TableName table, string path, CancellationToken token) =>
        session.ExportTableAsync(
            table, null, null, ExportFormat.Csv, new CsvExportOptions(Quote: CsvExportQuote.Always), path,
            cancellationToken: token);

    // A cancel only asks the core to stop, so the wait has its own bound and a call that ends late still fails.
    private static async Task<T> WithinAsync<T>(
        TimeSpan limit,
        string what,
        Func<CancellationToken, Task<T>> work,
        CancellationToken cancellationToken)
    {
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(limit);
        var started = Stopwatch.GetTimestamp();
        T result;
        try
        {
            result = await work(deadline.Token).WaitAsync(limit, cancellationToken);
        }
        catch (Exception error) when (error is TimeoutException
            || (error is OperationCanceledException && !cancellationToken.IsCancellationRequested))
        {
            throw new TimeoutException($"{what} ran past {limit}");
        }

        var elapsed = Stopwatch.GetElapsedTime(started);
        return elapsed <= limit ? result : throw new TimeoutException($"{what} took {elapsed}, past {limit}");
    }

    private static async Task<TimeSpan> ReadPageAsync(
        DatabaseSession session,
        TableName table,
        long offset,
        CancellationToken cancellationToken)
    {
        var started = Stopwatch.GetTimestamp();
        using var page = await session.ReadTablePageAsync(
            table, null, null, PageSize, offset, cancellationToken: cancellationToken);
        using var run = page.Run;
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        Assert.True(page.CanSeek);

        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("the page held no result set");
        Assert.Equal(PageSize, set.RowCount);
        using var cursor = set.OpenCursor();
        var window = cursor.Fetch(0, PageSize, 0, 2, LabelWidth);
        Assert.Equal(PageSize, window.RowCount);

        for (var row = 0; row < PageSize; row++)
        {
            var id = offset + row + 1;
            if (window.GetRaw(row, 0) != id)
            {
                Assert.Fail($"the page at offset {offset} row {row} held id {window.GetRaw(row, 0)}, not {id}");
            }

            CheckLabel(id, window.GetUtf8(row, 1));
        }

        return Stopwatch.GetElapsedTime(started);
    }

    private static void CheckLabel(long id, ReadOnlySpan<byte> label)
    {
        Span<byte> expected = stackalloc byte[LabelWidth];
        expected.Fill((byte)'0');
        Span<byte> digits = stackalloc byte[20];
        _ = Utf8Formatter.TryFormat(id, digits, out var written);
        digits[..written].CopyTo(expected[(LabelWidth - written)..]);
        if (!label.SequenceEqual(expected))
        {
            Assert.Fail($"row {id}'s label was {Encoding.UTF8.GetString(label)}");
        }
    }

    private static void CheckExport(string path)
    {
        using var reader = new StreamReader(path);
        Assert.Equal("\"id\",\"label\"", reader.ReadLine());
        for (var id = 1; id <= Rows; id++)
        {
            var line = reader.ReadLine();
            var label = id.ToString(CultureInfo.InvariantCulture).PadLeft(LabelWidth, '0');
            if (line != string.Create(CultureInfo.InvariantCulture, $"\"{id}\",\"{label}\""))
            {
                Assert.Fail($"line {id} of the export was {line}");
            }
        }

        Assert.Null(reader.ReadLine());
    }

    private static double Mebibytes(long bytes) => bytes / (1024.0 * 1024.0);

    // Windows cannot reset the process's lifetime peak working set, so the peak is sampled from a baseline.
    private sealed class ResidentPeak : IDisposable
    {
        private readonly Process _process = Process.GetCurrentProcess();
        private readonly Lock _gate = new();
        private readonly CancellationTokenSource _stop = new();
        private readonly long _baseline;
        private readonly Thread _sampler;
        private long _peak;

        private ResidentPeak()
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
            _process.Refresh();
            _baseline = _peak = _process.WorkingSet64;
            _sampler = new Thread(() =>
            {
                while (!_stop.Token.WaitHandle.WaitOne(TimeSpan.FromMilliseconds(10)))
                {
                    Touch();
                }
            })
            {
                IsBackground = true,
                Name = "working set sampler",
            };
            _sampler.Start();
        }

        public static ResidentPeak Start() => new();

        public void Touch()
        {
            lock (_gate)
            {
                _process.Refresh();
                _peak = Math.Max(_peak, _process.WorkingSet64);
            }
        }

        public long Growth()
        {
            Touch();
            lock (_gate)
            {
                return Math.Max(0, _peak - _baseline);
            }
        }

        public void Dispose()
        {
            _stop.Cancel();
            _sampler.Join();
            _stop.Dispose();
            _process.Dispose();
        }
    }
}
