namespace TablePro.Interop.Tests.Live;

public sealed class PostgresTests : SqlEngineTests
{
    private const string Database = "tablepro";
    private const string Schema = "public";

    protected override string CorpusFile => "postgres";

    protected override Task<DatabaseSession> OpenAsync(TableProCore core, string directory, CancellationToken cancellationToken)
    {
        var server = LiveServer.Require("POSTGRES");
        return ConnectAsync(
            core,
            new SavedConnection(null, "PostgreSQL", "postgres", LiveServer.Host, server.Port, Database, server.UserName, new TlsSettings(TlsMode.Prefer)),
            server.Secrets,
            cancellationToken);
    }

    protected override TableName Table(string name) => new(Schema, name);

    protected override string Qualified(string name) => $"\"{Schema}\".\"{name}\"";

    protected override string CorpusTableSql(string table) => $"CREATE TABLE {table} (id integer PRIMARY KEY, label text NOT NULL)";

    protected override string PeopleTableSql(string table) =>
        $"CREATE TABLE {table} (id integer PRIMARY KEY, name varchar(100) NOT NULL, note text)";

    [Fact]
    public async Task ASessionIsListedAndEndedAndAnsweredChangedTheSecondTime()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var (session, _) = await StartAsync(cancellationToken);
        var (_, victim) = await StartAsync(cancellationToken);
        var sql = $"DO $$ BEGIN PERFORM pg_sleep(60); /* {Unique} */ END $$";
        using var run = victim.Run(sql, cancellationToken: cancellationToken);

        ServerProcessInfo? listed = null;
        for (var read = 0; listed is null && read < 200; read++)
        {
            await Task.Delay(50, cancellationToken);
            var list = await session.ServerProcessesAsync(cancellationToken);
            listed = list.Processes.SingleOrDefault(process => process.Query == sql);
        }

        Assert.NotNull(listed);
        Assert.Equal(ProcessActivity.Running, listed.Activity);
        Assert.Equal([ProcessAction.Cancel, ProcessAction.Terminate], listed.Actions);
        using (var plan = session.PlanProcessAction(ProcessAction.Terminate, listed))
        {
            Assert.Equal(SaveGate.Confirm, plan.Gate);
            Assert.IsType<ProcessOutcome.Done>(await plan.RunAsync(confirmed: true, cancellationToken));
        }

        Assert.IsNotType<QueryOutcome.Completed>(await run.Completion);
        using var again = session.PlanProcessAction(ProcessAction.Terminate, listed);
        Assert.IsType<ProcessOutcome.Changed>(await again.RunAsync(confirmed: true, cancellationToken));
    }

    [Fact]
    public async Task AnEditorWhoseConnectionIsEndedSaysWhatItsRunsLeftThere()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var (_, editor) = await StartAsync(cancellationToken);
        var (_, other) = await StartAsync(cancellationToken);
        await ExecuteAsync(editor, $"SET application_name = 'lost_{Unique}'", cancellationToken);
        await ExecuteAsync(editor, "BEGIN", cancellationToken);
        await ExecuteAsync(editor, $"CREATE TEMP TABLE picked_{Unique} (id integer)", cancellationToken);
        Assert.Null(editor.Loss);
        Assert.Equal([SessionStateKind.TemporaryObjects, SessionStateKind.SessionSettings], editor.Held);

        await ExecuteAsync(
            other,
            $"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = 'lost_{Unique}'",
            cancellationToken);
        for (var read = 0; editor.Loss is null && read < 200; read++)
        {
            await Task.Delay(50, cancellationToken);
        }

        Assert.NotNull(editor.Loss);
        Assert.True(editor.Loss.InTransaction);
        Assert.Equal([SessionStateKind.TemporaryObjects, SessionStateKind.SessionSettings], editor.Loss.Kinds);
    }

    [Fact]
    public async Task ServerVariablesAndStatusAreReadable()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var session = await OpenServerAsync(cancellationToken);
        await AssertServerSettingsAsync(session, cancellationToken);
    }

    // PostgreSQL drops no database inside a transaction, so those run after the write that holds everything else.
    [Fact]
    public async Task ChangesHeldUntilSaveDropDatabasesLastAndARefusedOneKeepsWhatLanded()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var (session, editor) = await StartAsync(cancellationToken);
        var kept = await PeopleAsync(session, editor, cancellationToken);
        var (sales, shop, missing) = ($"sales_{Unique}", $"shop_{Unique}", $"missing_{Unique}");
        await ExecuteAsync(editor, $"CREATE SCHEMA {sales}", cancellationToken);
        await ExecuteAsync(editor, $"CREATE TABLE {sales}.orders (id integer)", cancellationToken);
        await ExecuteAsync(editor, $"CREATE DATABASE {shop}", cancellationToken);
        CatalogOperation dropMissing = new CatalogOperation.DropDatabase(missing, Force: false, Cluster: null);
        CatalogOperation dropShop = new CatalogOperation.DropDatabase(shop, Force: false, Cluster: null);
        CatalogOperation dropSales = new CatalogOperation.DropSchema(sales, Cascade: false);
        CatalogOperation dropOrders = new CatalogOperation.DropTable(new TableName(sales, "orders"), Cascade: false);
        CatalogOperation empty = new CatalogOperation.TruncateTable(kept, Cascade: false, RestartIdentity: false, Cluster: null);

        // The schema still holds a table, so its write is refused whole and no database is touched.
        using (var refused = session.PlanCatalogChanges([dropShop, dropSales, empty]))
        {
            Assert.IsType<CatalogChangeOutcome.Failed>(await refused.RunAsync(confirmed: true, cancellationToken));
        }

        Assert.Equal(3, await session.CountRowsAsync(kept, cancellationToken: cancellationToken));
        Assert.Contains(await session.GetDatabasesAsync(cancellationToken), database => database.Name == shop);

        using var change = session.PlanCatalogChanges([dropShop, dropMissing, dropSales, dropOrders, empty]);
        var outcome = await change.RunAsync(confirmed: true, cancellationToken);

        Assert.Equal([empty, dropOrders, dropSales, dropShop, dropMissing], change.Operations);
        Assert.Equal(4, Assert.IsType<CatalogChangeOutcome.Unknown>(outcome).Landed);
        Assert.Equal(0, await session.CountRowsAsync(kept, cancellationToken: cancellationToken));
        Assert.DoesNotContain(await session.RefreshSchemasAsync(cancellationToken), schema => schema.Name == sales);
        Assert.DoesNotContain(await session.GetDatabasesAsync(cancellationToken), database => database.Name == shop);
    }

    // pg_settings words its own descriptions; the statistics views describe nothing, so the app words each counter.
    [Fact]
    public async Task TheStatisticsCountersComeAsKeysTheAppWords()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var session = await OpenServerAsync(cancellationToken);

        var variables = await session.ServerVariablesAsync(cancellationToken);
        var status = await session.ServerStatusAsync(cancellationToken);

        Assert.Contains(variables, setting => setting.Description is ServerSettingText.Server);
        Assert.All(status, setting => Assert.IsType<ServerSettingText.App>(setting.Category));
        Assert.Contains(
            status, setting => setting.Description is ServerSettingText.App { Key: "postgres.xact_commit" });
    }
}
