namespace TablePro.Interop.Tests;

// SQLite runs in process, so these always run in CI; the networked engines are covered in Live/SqlEngineTests.
public sealed class QueryPlanTests
{
    [Fact]
    public async Task SqliteOffersOnePrefixExplainVariant()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var variant = Assert.Single(QueryPlans.VariantsFor(database.Session.EngineId));

        Assert.True(variant.IsSqlPrefix);
        Assert.Equal("sqliteQueryPlan", variant.Format);
        Assert.False(variant.RunsStatement);
    }

    [Fact]
    public async Task ExplainQueryPlanParsesIntoATree()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        var variant = Assert.Single(QueryPlans.VariantsFor(database.Session.EngineId));

        var outcome = await QueryPlans.ExplainAsync(
            database.Editor, variant, "SELECT * FROM people WHERE id > 0",
            cancellationToken: TestContext.Current.CancellationToken);

        var parsed = Assert.IsType<ExplainOutcome.Parsed>(outcome);
        Assert.NotEqual(string.Empty, parsed.Plan.RawText);
        Assert.Contains("people", Operations(parsed.Plan.Root), StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task ARefusedExplainComesBackFailed()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        var variant = Assert.Single(QueryPlans.VariantsFor(database.Session.EngineId));

        var outcome = await QueryPlans.ExplainAsync(
            database.Editor, variant, "SELECT * FROM missing",
            cancellationToken: TestContext.Current.CancellationToken);

        Assert.IsType<ExplainOutcome.Failed>(outcome);
    }

    [Fact]
    public void AMySqlTreePlanParsesThroughTheComposite()
    {
        var plan = QueryPlans.Parse("mysqlComposite", "-> Table scan on people  (cost=1.00 rows=3)");

        Assert.NotNull(plan);
        Assert.Equal("Table scan", plan!.Root.Operation);
        Assert.Equal("people", plan.Root.Relation);
    }

    [Fact]
    public void AnUnparsedFormatReturnsNull() => Assert.Null(QueryPlans.Parse("plainText", "whatever"));

    [Fact]
    public void SqlServerOffersTwoPlansItsDriverFetches()
    {
        var variants = QueryPlans.VariantsFor("mssql");

        Assert.Equal(["estimated", "actual"], variants.Select(variant => variant.Id));
        Assert.All(variants, variant => Assert.False(variant.IsSqlPrefix));
        Assert.All(variants, variant => Assert.Equal("sqlServerShowplanXML", variant.Format));
        Assert.Equal([false, true], variants.Select(variant => variant.RunsStatement));
    }

    [Fact]
    public void AShowplanDocumentParsesIntoATree()
    {
        const string Document =
            "<ShowPlanXML xmlns=\"http://schemas.microsoft.com/sqlserver/2004/07/showplan\"><BatchSequence><Batch>"
            + "<Statements><StmtSimple><QueryPlan CompileTime=\"2\"><RelOp NodeId=\"0\" PhysicalOp=\"Clustered Index Scan\" "
            + "LogicalOp=\"Clustered Index Scan\" EstimateRows=\"12\" EstimatedTotalSubtreeCost=\"0.0114\"><IndexScan>"
            + "<Object Schema=\"[dbo]\" Table=\"[orders]\" Index=\"[PK_orders]\"/></IndexScan></RelOp></QueryPlan>"
            + "</StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>";

        var plan = QueryPlans.Parse("sqlServerShowplanXML", Document);

        Assert.NotNull(plan);
        Assert.Equal("Clustered Index Scan", plan!.Root.Operation);
        Assert.Equal("orders", plan.Root.Relation);
        Assert.Equal(12, plan.Root.EstimatedRows);
        Assert.Equal(2, plan.PlanningTime);
    }

    [Fact]
    public async Task AVariantTheEngineDoesNotOfferEndsFailed()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        var sqlServer = QueryPlans.VariantsFor("mssql")[0];

        var outcome = await QueryPlans.ExplainAsync(
            database.Editor, sqlServer, "SELECT 1", cancellationToken: TestContext.Current.CancellationToken);
        using var run = database.Editor.Explain("nosuch", "SELECT 1", cancellationToken: TestContext.Current.CancellationToken);
        var unknown = await run.Completion;

        Assert.Equal("unsupported.query_plan", Assert.IsType<ExplainOutcome.Failed>(outcome).Error.Code);
        Assert.Equal("unsupported.query_plan", Assert.IsType<QueryOutcome.Failed>(unknown).Error.Code);
    }

    [Fact]
    public void AnUnknownEngineOffersNoVariants() => Assert.Empty(QueryPlans.VariantsFor("nosuch"));

    private static string Operations(QueryPlanNode node) =>
        node.Children.Aggregate(node.Operation, (text, child) => $"{text} {Operations(child)}");
}
