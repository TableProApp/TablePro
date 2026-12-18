using System.Diagnostics;
using System.Globalization;
using System.Text;
using TablePro.App.Model;

namespace TablePro.Interop.Tests.Live;

[CollectionDefinition("LiveLargeCatalog", DisableParallelization = true)]
public sealed class LiveLargeCatalogGroup;

[Collection("LiveLargeCatalog")]
public sealed class LargeCatalogTests(ITestOutputHelper output) : IAsyncDisposable
{
    private const int Tables = 50_000;
    private const int Schemas = 100;
    private const int TablesPerSchema = Tables / Schemas;
    private const int Fillers = 4;
    private const int ProbedSchema = Schemas / 2;
    private const int CompletionRows = 1_000;
    private const string Database = "tablepro_large";
    private const long MemoryLimit = 256L * 1024 * 1024;

    private static readonly TimeSpan SetupLimit = TimeSpan.FromSeconds(600);
    private static readonly TimeSpan ListingLimit = TimeSpan.FromSeconds(3);
    private static readonly TimeSpan SearchLimit = TimeSpan.FromMilliseconds(250);
    private static readonly TimeSpan CompletionLimit = TimeSpan.FromSeconds(8);
    private static readonly TimeSpan NarrowLimit = TimeSpan.FromMilliseconds(250);

    private static readonly string[] Kinds =
    [
        "accounts",
        "audit_log",
        "customers",
        "events",
        "invoices",
        "orders",
        "payments",
        "products",
        "sessions",
        "users",
    ];

    private static readonly string[] Searches = ["i", "in"];

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-large-catalog-").FullName;
    private readonly List<IAsyncDisposable> _open = [];
    private TableProCore? _core;

    private TableProCore Core => _core ??= TableProCore.Create(
        new HostConfiguration("live-large-catalog", _directory),
        new MemorySecretStore());

    [Fact]
    public Task Postgres100SchemasOf500TablesListSearchAndComplete() => RunAsync(Engine.Postgres);

    [Fact]
    public Task MySqlDatabaseOf50000TablesListsSearchesAndCompletes() => RunAsync(Engine.MySql);

    private async Task RunAsync(Engine engine)
    {
        Assert.SkipUnless(OperatingSystem.IsWindows(), "The large-catalog bounds are Windows bounds.");
        var cancellationToken = TestContext.Current.CancellationToken;
        var names = ExpectedNames(engine);
        var defaultNames = new HashSet<string>(
            engine == Engine.Postgres ? names.Take(TablesPerSchema) : names,
            StringComparer.Ordinal);
        var qualifiedNames = new HashSet<string>(
            engine == Engine.Postgres
                ? names.Skip(ProbedSchema * TablesPerSchema).Take(TablesPerSchema)
                : names,
            StringComparer.Ordinal);

        var fill = await FillWithinAsync(engine, cancellationToken);

        long growth;
        TimeSpan listing;
        TimeSpan searchRead;
        TimeSpan from;
        TimeSpan narrow;
        TimeSpan qualified;
        var searchTimes = new List<(string Query, int Count, TimeSpan Elapsed)>();
        using (var peak = WorkingSetPeak.Start())
        {
            var session = await OpenAsync(engine, "measured", cancellationToken);
            var culture = CultureInfo.CurrentCulture;
            var listingStarted = Stopwatch.StartNew();
            var schemas = await session.GetSchemasAsync(cancellationToken);
            var shown = schemas.Where(schema => !schema.IsSystem).ToArray();
            List<ObjectEntry> objects = new(Tables);
            List<IReadOnlyList<ObjectFolder>> tree = new(shown.Length);
            foreach (var schema in shown)
            {
                var inSchema = await session.RefreshObjectsAsync(
                    ObjectScope.Schema(schema.Name),
                    cancellationToken);
                objects.AddRange(inSchema);
                var folders = await Task.Run(
                    () => ObjectFolders.Group(inSchema, culture),
                    cancellationToken);
                Assert.Equal(
                    engine == Engine.Postgres ? TablesPerSchema : Tables,
                    Assert.Single(folders, folder => folder.Kind == FolderKind.Tables).Objects.Count);
                tree.Add(folders);
            }

            listing = listingStarted.Elapsed;
            peak.Touch();

            // The sidebar's search reads its catalog the way WorkspaceView.OnFilterChanged does.
            var searchStarted = Stopwatch.StartNew();
            var searchScope = engine == Engine.Postgres ? ObjectScope.AllSchemas : ObjectScope.DefaultSchema;
            var searchable = await session.GetObjectsAsync(searchScope, cancellationToken);
            var catalog = await Task.Run(() => new ObjectCatalog(searchable, culture), cancellationToken);
            searchRead = searchStarted.Elapsed;
            peak.Touch();
            Assert.Equal(Tables, searchable.Count(entry => entry.Kind == ObjectKind.Table));

            Assert.Equal(engine == Engine.Postgres ? Schemas : 1, shown.Length);
            Assert.Equal(shown.Length, tree.Count);
            Assert.Equal(Tables, objects.Count);
            Assert.Equal(
                names.Order(StringComparer.Ordinal),
                objects.Select(entry => entry.Name).Order(StringComparer.Ordinal));

            foreach (var query in Searches)
            {
                var expected = names.Count(name => name.Contains(query, StringComparison.OrdinalIgnoreCase));
                var filterStarted = Stopwatch.StartNew();
                var found = await Task.Run(() => catalog.Filter(query, cancellationToken), cancellationToken);
                var elapsed = filterStarted.Elapsed;
                peak.Touch();
                Assert.Equal(expected, found.Count);
                Assert.All(found, entry => Assert.True(
                    entry.Name.Contains(query, StringComparison.OrdinalIgnoreCase),
                    $"{entry.Name} does not contain {query}"));
                searchTimes.Add((query, found.Count, elapsed));
            }

            // Connecting read only the default schema, so the qualified completion reads its schema from the server.
            var editing = await OpenAsync(engine, "completion", cancellationToken);
            var fromText = "SELECT * FROM ";
            var fromStarted = Stopwatch.StartNew();
            using var completion = await editing.CompleteAsync(
                fromText,
                fromText.Length,
                asked: true,
                cancellationToken: cancellationToken);
            Assert.NotNull(completion);
            var fromPage = completion.Rank(string.Empty, CompletionRows);
            from = fromStarted.Elapsed;
            peak.Touch();
            AssertTables(completion, string.Empty, fromPage, defaultNames);

            var narrowStarted = Stopwatch.StartNew();
            var narrowPage = completion.Rank("i", CompletionRows);
            narrow = narrowStarted.Elapsed;
            peak.Touch();
            AssertTables(completion, "i", narrowPage, [.. defaultNames.Where(name => name.Contains('i'))]);

            var qualifiedText = engine == Engine.Postgres
                ? $"SELECT * FROM {Schema(ProbedSchema)}."
                : $"SELECT * FROM {Database}.";
            var qualifiedStarted = Stopwatch.StartNew();
            using var qualifiedCompletion = await editing.CompleteAsync(
                qualifiedText,
                qualifiedText.Length,
                asked: true,
                cancellationToken: cancellationToken);
            Assert.NotNull(qualifiedCompletion);
            var qualifiedPage = qualifiedCompletion.Rank(string.Empty, CompletionRows);
            qualified = qualifiedStarted.Elapsed;
            peak.Touch();
            AssertTables(qualifiedCompletion, string.Empty, qualifiedPage, qualifiedNames);
            growth = peak.Growth();
        }

        var missed = new List<string>();
        void Bound(string step, TimeSpan elapsed, TimeSpan limit)
        {
            if (elapsed > limit)
            {
                missed.Add($"{step} took {elapsed}, past {limit}");
            }
        }

        Bound("the first listing", listing, ListingLimit);
        Bound("the search's catalog read", searchRead, ListingLimit);
        foreach (var (query, _, elapsed) in searchTimes)
        {
            Bound($"the search for {query}", elapsed, SearchLimit);
        }

        Bound("the completion after FROM", from, CompletionLimit);
        Bound("the completion narrowed by i", narrow, NarrowLimit);
        Bound("the completion after a schema's dot", qualified, CompletionLimit);
        if (growth > MemoryLimit)
        {
            missed.Add(
                $"the catalog raised the working set by {Mebibytes(growth):F1} MiB, "
                + $"past {Mebibytes(MemoryLimit):F1} MiB");
        }

        output.WriteLine(
            $"{engine} catalog of {Tables:N0} tables: filled in {fill.TotalSeconds:F2} s; "
            + $"listing {listing.TotalMilliseconds:F1} ms; search read {searchRead.TotalMilliseconds:F1} ms; "
            + string.Join(", ", searchTimes.Select(search =>
                $"search {search.Query} {search.Elapsed.TotalMilliseconds:F1} ms ({search.Count:N0} rows)"))
            + $"; FROM {from.TotalMilliseconds:F1} ms; narrow {narrow.TotalMilliseconds:F1} ms; "
            + $"qualified {qualified.TotalMilliseconds:F1} ms; growth {Mebibytes(growth):F1} MiB");
        Assert.True(missed.Count == 0, $"{engine}: {string.Join("; ", missed)}");
    }

    // A cancel only asks the core to stop, so the wait has its own bound too.
    private async Task<TimeSpan> FillWithinAsync(Engine engine, CancellationToken cancellationToken)
    {
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(SetupLimit);
        try
        {
            return await FillAsync(engine, deadline.Token).WaitAsync(SetupLimit, cancellationToken);
        }
        catch (Exception error) when (error is TimeoutException
            || (error is OperationCanceledException && !cancellationToken.IsCancellationRequested))
        {
            throw new TimeoutException($"{engine} filling ran past {SetupLimit}");
        }
    }

    private async Task<TimeSpan> FillAsync(Engine engine, CancellationToken cancellationToken)
    {
        await ResetAsync(engine, cancellationToken);
        var fillers = await OpenFillersAsync(engine, cancellationToken);
        var started = Stopwatch.StartNew();
        if (engine == Engine.Postgres)
        {
            var groups = Enumerable.Range(0, Schemas).GroupBy(schema => schema % Fillers);
            await Task.WhenAll(groups.Select(async group =>
            {
                var editor = fillers[group.Key].Editor;
                foreach (var schema in group)
                {
                    if (schema > 0)
                    {
                        await ExecuteAsync(editor, $"CREATE SCHEMA {Identifier(Schema(schema))}", cancellationToken);
                    }

                    for (var from = schema * TablesPerSchema; from < (schema + 1) * TablesPerSchema; from += 100)
                    {
                        await ExecuteAsync(editor, PostgresBatch(Schema(schema), from), cancellationToken);
                    }
                }
            }));
        }
        else
        {
            var share = Tables / Fillers;
            await Task.WhenAll(Enumerable.Range(0, Fillers).Select(async filler =>
            {
                var editor = fillers[filler].Editor;
                var from = filler * share;
                var to = filler == Fillers - 1 ? Tables : from + share;
                for (var index = from; index < to; index++)
                {
                    await ExecuteAsync(
                        editor,
                        $"CREATE TABLE {MySqlIdentifier(TableName(index))} "
                        + "(id int PRIMARY KEY, created_at timestamp NULL) ENGINE=MEMORY",
                        cancellationToken);
                }
            }));
        }

        started.Stop();
        return started.Elapsed;
    }

    private async Task ResetAsync(Engine engine, CancellationToken cancellationToken)
    {
        var session = await OpenAsync(engine, "reset", cancellationToken);
        var editor = await session.OpenEditorAsync(cancellationToken);
        _open.Add(editor);
        if (engine == Engine.Postgres)
        {
            var schemas = await session.GetSchemasAsync(cancellationToken);
            foreach (var schema in schemas.Where(schema => !schema.IsSystem && schema.Name != "public"))
            {
                await ExecuteAsync(
                    editor,
                    $"DROP SCHEMA IF EXISTS {Identifier(schema.Name)} CASCADE",
                    cancellationToken);
            }

            await ExecuteAsync(editor, "DROP SCHEMA IF EXISTS public CASCADE", cancellationToken);
            await ExecuteAsync(editor, "CREATE SCHEMA public", cancellationToken);
            return;
        }

        var tables = (await session.GetObjectsAsync(ObjectScope.DefaultSchema, cancellationToken))
            .Where(entry => entry.Kind == ObjectKind.Table)
            .Select(entry => entry.Name)
            .ToArray();
        foreach (var chunk in tables.Chunk(500))
        {
            await ExecuteAsync(
                editor,
                $"DROP TABLE {string.Join(", ", chunk.Select(MySqlIdentifier))}",
                cancellationToken);
        }
    }

    private async Task<List<(DatabaseSession Session, QueryEditor Editor)>> OpenFillersAsync(
        Engine engine,
        CancellationToken cancellationToken)
    {
        List<(DatabaseSession Session, QueryEditor Editor)> fillers = [];
        for (var index = 0; index < Fillers; index++)
        {
            var session = await OpenAsync(engine, $"filler {index}", cancellationToken);
            var editor = await session.OpenEditorAsync(cancellationToken);
            _open.Add(editor);
            fillers.Add((session, editor));
        }

        return fillers;
    }

    private async Task<DatabaseSession> OpenAsync(Engine engine, string name, CancellationToken cancellationToken)
    {
        var postgres = engine == Engine.Postgres;
        var server = LiveServer.Require(postgres ? "POSTGRES_LARGE" : "MYSQL_LARGE");
        var saved = await Core.Library.SaveAsync(
            new SavedConnection(
                null,
                name,
                postgres ? "postgres" : "mysql",
                LiveServer.Host,
                server.Port,
                Database,
                server.UserName,
                new TlsSettings(postgres ? TlsMode.Prefer : TlsMode.Require)),
            server.Secrets);
        var session = await Core.ConnectAsync(saved.Id!.Value, cancellationToken: cancellationToken);
        _open.Add(session);
        return session;
    }

    private static string[] ExpectedNames(Engine engine)
    {
        var names = new string[Tables];
        var at = 0;
        if (engine == Engine.Postgres)
        {
            for (var schema = 0; schema < Schemas; schema++)
            {
                for (var index = schema * TablesPerSchema; index < (schema + 1) * TablesPerSchema; index++)
                {
                    names[at++] = TableName(index);
                }
            }
        }
        else
        {
            for (var index = 0; index < Tables; index++)
            {
                names[at++] = TableName(index);
            }
        }

        return names;
    }

    private static string TableName(int index) =>
        string.Create(CultureInfo.InvariantCulture, $"{Kinds[index % Kinds.Length]}_{index / Kinds.Length:D5}");

    private static string Schema(int schema) =>
        schema == 0 ? "public" : string.Create(CultureInfo.InvariantCulture, $"tenant_{schema:D3}");

    private static string Identifier(string name) => $"\"{name.Replace("\"", "\"\"", StringComparison.Ordinal)}\"";

    private static string MySqlIdentifier(string name) => $"`{name.Replace("`", "``", StringComparison.Ordinal)}`";

    private static string PostgresBatch(string schema, int from)
    {
        var sql = new StringBuilder("DO $fill$ BEGIN ");
        for (var index = from; index < Math.Min(from + 100, Tables); index++)
        {
            sql.Append("CREATE TABLE ")
                .Append(Identifier(schema))
                .Append('.')
                .Append(Identifier(TableName(index)))
                .Append(" (id integer PRIMARY KEY, created_at timestamptz);");
        }

        return sql.Append(" END $fill$").ToString();
    }

    private static async Task ExecuteAsync(QueryEditor editor, string sql, CancellationToken cancellationToken)
    {
        using var run = editor.Run(sql, cancellationToken: cancellationToken);
        var outcome = await run.Completion;
        if (outcome is QueryOutcome.Failed failed)
        {
            var shown = sql.Length <= 200 ? sql : sql[..200];
            Assert.Fail($"{shown} failed: {failed.Error.Code} {failed.Error.Message}");
        }

        Assert.IsType<QueryOutcome.Completed>(outcome);
    }

    // The page shown, then every proposal ranked, untimed, so a completion that dropped tables cannot pass.
    private static void AssertTables(SqlCompletion completion, string word, CompletionPage page, HashSet<string> expected)
    {
        var shown = TableLabels(page);
        Assert.NotEmpty(shown);
        Assert.All(shown, table => Assert.True(expected.Contains(table), $"completion offered {table}"));
        Assert.Equal(Math.Min(expected.Count, CompletionRows), shown.Length);
        var all = TableLabels(completion.Rank(word, page.Total));
        Assert.Equal(all.Length, all.Distinct(StringComparer.Ordinal).Count());
        Assert.True(expected.SetEquals(all), $"completion ranked {all.Length:N0} tables for {expected.Count:N0}");
    }

    private static string[] TableLabels(CompletionPage page) =>
        [.. page.Items.Where(item => item.Kind == CompletionKind.Table).Select(item => item.Label)];

    private static double Mebibytes(long bytes) => bytes / (1024.0 * 1024.0);

    public async ValueTask DisposeAsync()
    {
        for (var index = _open.Count - 1; index >= 0; index--)
        {
            await _open[index].DisposeAsync();
        }

        _core?.Dispose();
        try
        {
            Directory.Delete(_directory, recursive: true);
        }
        catch (IOException)
        {
            // A server's connection may still be closing on the core's threads.
        }

        GC.SuppressFinalize(this);
    }

    private enum Engine
    {
        Postgres,
        MySql,
    }

    // Windows cannot reset the process's lifetime peak working set, so the peak is sampled.
    private sealed class WorkingSetPeak : IDisposable
    {
        private static readonly TimeSpan Interval = TimeSpan.FromMilliseconds(10);

        private readonly Process _process = Process.GetCurrentProcess();
        private readonly Lock _gate = new();
        private readonly ManualResetEventSlim _stop = new();
        private readonly long _baseline;
        private readonly Thread _sampler;
        private long _peak;
        private bool _disposed;

        private WorkingSetPeak()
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
                Name = "large catalog resident peak",
            };
            _sampler.Start();
        }

        public static WorkingSetPeak Start() => new();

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
                _process.Refresh();
                _peak = Math.Max(_peak, _process.WorkingSet64);
            }
        }
    }
}