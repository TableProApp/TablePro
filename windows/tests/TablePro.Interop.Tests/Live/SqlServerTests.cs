namespace TablePro.Interop.Tests.Live;

public sealed class SqlServerTests : SqlEngineTests
{
    private const string Database = "tablepro";

    protected override string CorpusFile => "mssql";

    [Fact]
    public async Task AWindowsLoginSignsInAsTheAccountRunningTheTests()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var server = LiveServer.Require("MSSQL");
        await using var session = await ConnectAsync(
            Core,
            Connection(server) with { Database = "master", UserName = string.Empty, IntegratedAuth = true },
            ConnectionSecrets.None,
            cancellationToken);
        await using var editor = await session.OpenEditorAsync(cancellationToken);
        using var run = editor.Run("SELECT SUSER_SNAME()", cancellationToken: cancellationToken);

        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var set = run.GetResultSet(0);
        Assert.NotNull(set);
        Assert.Equal($@"{Environment.UserDomainName}\{Environment.UserName}", set.GetCellText(0, 0), ignoreCase: true);
    }

    [Fact]
    public async Task TheEstimatedPlanOnlyPlansAndTheActualPlanRunsAndCountsRows()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var (session, editor) = await StartAsync(cancellationToken);
        var table = await PeopleAsync(session, editor, cancellationToken);
        var qualified = Qualified(table.Name);
        var variants = QueryPlans.VariantsFor(session.EngineId);
        var estimated = Assert.Single(variants, variant => variant.Id == "estimated");
        var actual = Assert.Single(variants, variant => variant.Id == "actual");
        var insert = $"INSERT INTO {qualified} (id, name) VALUES (99, N'Planned')";

        var planned = await QueryPlans.ExplainAsync(editor, estimated, insert, cancellationToken: cancellationToken);
        var ran = await QueryPlans.ExplainAsync(editor, actual, $"SELECT id FROM {qualified}", cancellationToken: cancellationToken);
        using var count = editor.Run($"SELECT COUNT(*) FROM {qualified} WHERE id = 99", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await count.Completion);
        using var counted = count.GetResultSet(0);

        var estimatedPlan = Assert.IsType<ExplainOutcome.Parsed>(planned).Plan;
        Assert.NotNull(estimatedPlan.Root.EstimatedTotalCost);
        Assert.Equal("0", counted!.GetCellText(0, 0));
        var actualPlan = Assert.IsType<ExplainOutcome.Parsed>(ran).Plan;
        Assert.Equal(3, actualPlan.Root.ReportedTotalActualRows);
        Assert.Empty(session.GateExplain(insert, estimated).Confirm);
    }

    [Fact]
    public async Task ARefusedStatementFailsThePlanAndTheEditorRunsAgain()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var (session, editor) = await StartAsync(cancellationToken);
        var actual = Assert.Single(QueryPlans.VariantsFor(session.EngineId), variant => variant.Id == "actual");

        var outcome = await QueryPlans.ExplainAsync(
            editor, actual, "SELECT * FROM dbo.no_such_table", cancellationToken: cancellationToken);
        using var after = editor.Run("SELECT 41 + 1", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await after.Completion);
        using var set = after.GetResultSet(0);

        Assert.IsType<ExplainOutcome.Failed>(outcome);
        Assert.Equal("42", set!.GetCellText(0, 0));
        Assert.False(editor.IsLost);
    }

    protected override async Task<DatabaseSession> OpenAsync(TableProCore core, string directory, CancellationToken cancellationToken)
    {
        var server = LiveServer.Require("MSSQL");
        await using (var master = await ConnectAsync(core, Connection(server) with { Database = "master" }, server.Secrets, cancellationToken))
        {
            await using var editor = await master.OpenEditorAsync(cancellationToken);
            await ExecuteAsync(editor, $"IF DB_ID(N'{Database}') IS NULL CREATE DATABASE {Database}", cancellationToken);
        }

        return await ConnectAsync(core, Connection(server), server.Secrets, cancellationToken);
    }

    protected override TableName Table(string name) => new("dbo", name);

    protected override string Qualified(string name) => $"[dbo].[{name}]";

    protected override string Text(string value) => "N" + base.Text(value);

    protected override string CorpusTableSql(string table) => $"CREATE TABLE {table} (id int PRIMARY KEY, label nvarchar(200) NOT NULL)";

    protected override string PeopleTableSql(string table) =>
        $"CREATE TABLE {table} (id int PRIMARY KEY, name nvarchar(100) NOT NULL, note nvarchar(max))";

    [Fact]
    public async Task ServerVariablesAndStatusAreReadable()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var session = await OpenServerAsync(cancellationToken);
        await AssertServerSettingsAsync(session, cancellationToken);
    }

    // A counter named per second holds a count since the server started, and a ratio is read over its base counter.
    [Fact]
    public async Task ACounterReadsAsATotalOrAPercentageByItsType()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var session = await OpenServerAsync(cancellationToken);

        var status = await session.ServerStatusAsync(cancellationToken);

        Assert.Contains(status, setting => setting.Name.EndsWith("Batch Requests/sec", StringComparison.Ordinal)
            && setting.Measure == ServerSettingMeasure.Total);
        Assert.Contains(status, setting => setting.Name.EndsWith("Buffer cache hit ratio", StringComparison.Ordinal)
            && setting.Unit == "%" && setting.Measure == ServerSettingMeasure.Value);
        Assert.Contains(status, setting => setting.Description is ServerSettingText.App { Key: "mssql.cpu_count" });
    }

    // core/crates/drivers/mssql/tests/windows/sql-server.ps1 gives the server a self-signed certificate for localhost.
    private static SavedConnection Connection(LiveServer server) => new(
        null,
        "SQL Server",
        "mssql",
        "localhost",
        server.Port,
        Database,
        server.UserName,
        new TlsSettings(TlsMode.VerifyFull, CaFile: Environment.GetEnvironmentVariable("TABLEPRO_TEST_MSSQL_WINDOWS_CA")));
}
