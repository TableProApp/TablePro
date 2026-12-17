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
    public async Task ServerVariablesAndStatusAreReadable()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var session = await OpenServerAsync(cancellationToken);
        await AssertServerSettingsAsync(session, cancellationToken);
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
