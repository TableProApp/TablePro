using System.Buffers.Text;
using System.Diagnostics;
using System.Globalization;
using System.Text;

namespace TablePro.Interop.Tests;

[Collection(Timing.Name)]
public sealed class LargeTableTests(ITestOutputHelper output)
{
    private const int Rows = 1_000_000;
    private const int LabelWidth = 100;
    private const int PageSize = 1_000;
    private const long MemoryLimit = 64L * 1024 * 1024;

    private static readonly TimeSpan FillLimit = TimeSpan.FromSeconds(120);

    // The interop reads a page by its offset, where the core case seeks past a key.
    private static readonly TimeSpan WalkLimit = TimeSpan.FromSeconds(240);

    private static readonly TimeSpan PageLimit = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan ExportLimit = TimeSpan.FromSeconds(90);

    [Fact]
    public async Task AMillionRowSqliteTablePagesToItsEndAndExportsWithinBounds()
    {
        Assert.SkipUnless(OperatingSystem.IsWindows(), "The paging and resident-memory bounds are Windows bounds.");
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var table = new TableName(null, "million");

        var filled = Stopwatch.StartNew();
        await database.ExecuteAsync("CREATE TABLE million (id INTEGER PRIMARY KEY, label TEXT NOT NULL)");
        await database.ExecuteAsync(
            "WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 1000000) " +
            "INSERT INTO million (id, label) SELECT n, printf('%0100d', n) FROM numbers");
        filled.Stop();
        Assert.True(filled.Elapsed <= FillLimit, $"filling {Rows:N0} rows took {filled.Elapsed}");

        // The first page and a small export load the code both measured walks run.
        var warmed = await ReadPageAsync(database.Session, table, 0, cancellationToken);
        Assert.Equal(1, warmed.FirstId);
        await database.ExecuteAsync("CREATE TABLE warm (id INTEGER PRIMARY KEY, label TEXT NOT NULL)");
        await database.ExecuteAsync(
            "WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 1000) " +
            "INSERT INTO warm (id, label) SELECT n, printf('%0100d', n) FROM numbers");
        var directory = Path.GetDirectoryName(database.Path)!;
        var warmPath = Path.Combine(directory, "warm.csv");
        var warmRows = await database.Session.ExportTableAsync(
            new TableName(null, "warm"), null, null, ExportFormat.Csv,
            new CsvExportOptions(Quote: CsvExportQuote.Always), warmPath, cancellationToken: cancellationToken);
        Assert.Equal(1000, warmRows);
        File.Delete(warmPath);

        var counted = Stopwatch.StartNew();
        var total = await database.Session.CountRowsAsync(table, cancellationToken: cancellationToken);
        counted.Stop();
        Assert.Equal(Rows, total);

        PageSnapshot? first = null;
        PageSnapshot? last = null;
        long pagingGrowth;
        var pageTimes = new List<double>(Rows / PageSize);
        var slowest = TimeSpan.Zero;
        var slowestOffset = -1L;
        var pages = 0;
        Stopwatch walked;
        using (var pagingPeak = ResidentPeak.Start())
        {
            walked = Stopwatch.StartNew();
            for (long offset = 0; offset < Rows; offset += PageSize)
            {
                var page = await ReadPageAsync(database.Session, table, offset, cancellationToken);
                pages++;
                pageTimes.Add(page.Elapsed.TotalMilliseconds);
                if (page.Elapsed > slowest)
                {
                    slowest = page.Elapsed;
                    slowestOffset = offset;
                }

                Assert.True(
                    page.Elapsed <= PageLimit,
                    $"the page at offset {offset} took {page.Elapsed.TotalMilliseconds:F1} ms, past {PageLimit.TotalMilliseconds:F0} ms");
                Assert.True(
                    walked.Elapsed <= WalkLimit,
                    $"the walk reached offset {offset} in {walked.Elapsed}, past {WalkLimit}");

                if (offset == 0)
                {
                    first = page;
                }

                if (offset == Rows - PageSize)
                {
                    last = page;
                }

                pagingPeak.Touch();
            }

            var lastPage = await ReadPageAsync(database.Session, table, Rows - PageSize, cancellationToken);
            pagingGrowth = pagingPeak.Growth();
            Assert.True(
                lastPage.Elapsed <= PageLimit,
                $"the last page took {lastPage.Elapsed.TotalMilliseconds:F1} ms, past {PageLimit.TotalMilliseconds:F0} ms");
            Assert.Equal(Rows - PageSize + 1, lastPage.FirstId);
            Assert.Equal(Rows, lastPage.LastId);
        }

        walked.Stop();
        Assert.NotNull(first);
        Assert.NotNull(last);
        Assert.Equal(1, first.FirstId);
        Assert.Equal(PageSize, first.LastId);
        Assert.Equal(Rows - PageSize + 1, last.FirstId);
        Assert.Equal(Rows, last.LastId);
        Assert.Equal(Rows / PageSize, pages);
        Assert.True(pagingGrowth <= MemoryLimit, $"paging raised the working set by {Mebibytes(pagingGrowth):F1} MiB");

        var sortedTimes = pageTimes.Order().ToList();
        output.WriteLine(string.Create(
            CultureInfo.InvariantCulture,
            $"fill {filled.Elapsed.TotalSeconds:F2} s; count {total:N0} in {counted.Elapsed.TotalMilliseconds:F1} ms; " +
            $"walk {pages:N0} pages in {walked.Elapsed.TotalSeconds:F2} s; " +
            $"slowest {slowest.TotalMilliseconds:F1} ms at offset {slowestOffset:N0}; " +
            $"p50 {sortedTimes[sortedTimes.Count / 2]:F1} ms p95 {sortedTimes[sortedTimes.Count * 95 / 100]:F1} ms; " +
            $"early {pageTimes.Take(100).Average():F1} ms deep {pageTimes.Skip(pageTimes.Count - 100).Average():F1} ms; " +
            $"paging growth {Mebibytes(pagingGrowth):F1} MiB"));

        var exportPath = Path.Combine(directory, "million.csv");
        long exported;
        long exportGrowth;
        Stopwatch exportTime;
        using (var exportPeak = ResidentPeak.Start())
        {
            exportTime = Stopwatch.StartNew();
            exported = await database.Session.ExportTableAsync(
                table, null, null, ExportFormat.Csv, new CsvExportOptions(Quote: CsvExportQuote.Always),
                exportPath, cancellationToken: cancellationToken);
            exportTime.Stop();
            exportGrowth = exportPeak.Growth();
        }

        Assert.Equal(Rows, exported);
        Assert.True(exportTime.Elapsed <= ExportLimit, $"the export took {exportTime.Elapsed}, past {ExportLimit}");
        Assert.True(exportGrowth <= MemoryLimit, $"the export raised the working set by {Mebibytes(exportGrowth):F1} MiB");

        var checkedFile = Stopwatch.StartNew();
        var bytes = CheckExport(exportPath);
        checkedFile.Stop();
        output.WriteLine(string.Create(
            CultureInfo.InvariantCulture,
            $"last page {last.Elapsed.TotalMilliseconds:F1} ms; " +
            $"export {exported:N0} rows in {exportTime.Elapsed.TotalSeconds:F2} s; {bytes:N0} bytes; " +
            $"growth {Mebibytes(exportGrowth):F1} MiB; checked the file in {checkedFile.Elapsed.TotalSeconds:F2} s"));
    }

    private static async Task<PageSnapshot> ReadPageAsync(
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
        Assert.Equal(2, page.VisibleColumns);

        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("the page held no result set");
        Assert.Equal(PageSize, set.RowCount);
        using var cursor = set.OpenCursor();
        var window = cursor.Fetch(0, PageSize, 0, 2, LabelWidth);
        Assert.Equal(0, window.FirstRow);
        Assert.Equal(0, window.FirstColumn);
        Assert.Equal(2, window.ColumnCount);
        Assert.Equal(PageSize, window.RowCount);
        Assert.Equal(PageSize, window.TotalRows);
        Assert.True(window.IsFinished);

        for (var row = 0; row < PageSize; row++)
        {
            var id = offset + row + 1;
            var actual = window.GetRaw(row, 0);
            if (actual != id)
            {
                Assert.Fail($"the page at offset {offset} row {row} held id {actual}, not {id}");
            }

            CheckLabel(id, window.GetUtf8(row, 1));
        }

        var elapsed = Stopwatch.GetElapsedTime(started);
        return new PageSnapshot(window.GetRaw(0, 0), window.GetRaw(PageSize - 1, 0), elapsed);
    }

    private static void CheckLabel(long id, ReadOnlySpan<byte> label)
    {
        if (label.Length != LabelWidth)
        {
            Assert.Fail($"row {id}'s label holds {label.Length} bytes, not {LabelWidth}");
        }

        Span<byte> expected = stackalloc byte[LabelWidth];
        expected.Fill((byte)'0');
        Span<byte> digits = stackalloc byte[20];
        if (!Utf8Formatter.TryFormat(id, digits, out var written))
        {
            throw new InvalidOperationException($"row {id}'s id did not fit {digits.Length} bytes");
        }

        digits[..written].CopyTo(expected[(LabelWidth - written)..]);
        if (!label.SequenceEqual(expected))
        {
            Assert.Fail($"row {id}'s label was {Encoding.UTF8.GetString(label)}");
        }
    }

    private static long CheckExport(string path)
    {
        var length = new FileInfo(path).Length;
        using var reader = new StreamReader(path);
        Assert.Equal("\"id\",\"label\"", reader.ReadLine());
        for (var id = 1; id <= Rows; id++)
        {
            var line = reader.ReadLine();
            var expected = string.Create(
                CultureInfo.InvariantCulture,
                $"\"{id}\",\"{id.ToString(CultureInfo.InvariantCulture).PadLeft(LabelWidth, '0')}\"");
            if (!string.Equals(line, expected, StringComparison.Ordinal))
            {
                Assert.Fail($"line {id} of the export was {line}");
            }
        }

        Assert.Null(reader.ReadLine());
        return length;
    }

    private static double Mebibytes(long bytes) => bytes / (1024.0 * 1024.0);

    private sealed record PageSnapshot(long FirstId, long LastId, TimeSpan Elapsed);

    // Windows cannot reset the process's lifetime peak working set, so the peak is sampled.
    private sealed class ResidentPeak : IDisposable
    {
        private static readonly TimeSpan Interval = TimeSpan.FromMilliseconds(10);

        private readonly Process _process = Process.GetCurrentProcess();
        private readonly Lock _gate = new();
        private readonly ManualResetEventSlim _stop = new();
        private readonly long _baseline;
        private readonly Thread _sampler;
        private long _peak;
        private bool _disposed;

        private ResidentPeak()
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
            _process.Refresh();
            _baseline = _process.WorkingSet64;
            _peak = _baseline;
            _sampler = new Thread(SampleUntilStopped)
            {
                IsBackground = true,
                Name = "resident peak",
            };
            _sampler.Start();
        }

        public static ResidentPeak Start() => new();

        public void Touch() => Sample();

        public long Growth()
        {
            Sample();
            lock (_gate)
            {
                return Math.Max(0, _peak - _baseline);
            }
        }

        public void Dispose()
        {
            lock (_gate)
            {
                if (_disposed)
                {
                    return;
                }

                _disposed = true;
            }

            _stop.Set();
            _sampler.Join();
            _stop.Dispose();
            _process.Dispose();
        }

        private void SampleUntilStopped()
        {
            while (!_stop.Wait(Interval))
            {
                Sample();
            }
        }

        private void Sample()
        {
            lock (_gate)
            {
                if (_disposed)
                {
                    return;
                }

                _process.Refresh();
                _peak = Math.Max(_peak, _process.WorkingSet64);
            }
        }
    }
}
