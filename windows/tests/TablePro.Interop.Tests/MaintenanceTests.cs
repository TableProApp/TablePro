namespace TablePro.Interop.Tests;

public sealed class MaintenanceTests
{
    [Fact]
    public async Task AVacuumRunsOnceItsQuestionIsAnswered()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();

        var offered = database.Session.MaintenanceOperations();
        var vacuum = offered.Single(info => info.Operation == MaintenanceOperation.Vacuum);
        Assert.Equal(MaintenanceScope.Database, vacuum.Scope);
        Assert.Empty(vacuum.AppliesTo);
        Assert.Equal(
            [MaintenanceOperation.Vacuum, MaintenanceOperation.Analyze, MaintenanceOperation.Reindex, MaintenanceOperation.IntegrityCheck],
            [.. offered.Select(info => info.Operation)]);

        using var plan = database.Session.PlanMaintenance(
            MaintenanceOperation.Vacuum,
            new Dictionary<string, string>(),
            new MaintenanceTargetArg(null, null, null));
        Assert.Equal(["VACUUM"], plan.Statements);
        Assert.Equal(SaveGate.Run, plan.Gate);
        var outcome = await plan.RunAsync(confirmed: true, cancellationToken);

        Assert.Empty(Assert.IsType<MaintenanceOutcome.Done>(outcome).Notes);
    }

    [Fact]
    public async Task TheIntegrityCheckReadsACleanAnswerAsNoNews()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)");

        var check = database.Session.MaintenanceOperations().Single(info => info.Operation == MaintenanceOperation.IntegrityCheck);
        Assert.Equal(MaintenanceScope.Database, check.Scope);
        using var plan = database.Session.PlanMaintenance(
            MaintenanceOperation.IntegrityCheck,
            new Dictionary<string, string>(),
            new MaintenanceTargetArg(null, null, null));
        Assert.Equal(["PRAGMA integrity_check"], plan.Statements);
        var outcome = await plan.RunAsync(confirmed: true, cancellationToken);

        Assert.Empty(Assert.IsType<MaintenanceOutcome.Done>(outcome).Notes);
    }

    [Fact]
    public async Task AVacuumRunsOnlyOnce()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var plan = database.Session.PlanMaintenance(
            MaintenanceOperation.Vacuum,
            new Dictionary<string, string>(),
            new MaintenanceTargetArg(null, null, null));
        await plan.RunAsync(confirmed: true, cancellationToken);

        var again = await Assert.ThrowsAsync<TableProException>(
            () => plan.RunAsync(confirmed: true, cancellationToken));

        Assert.Equal("catalog.already_run", again.Code);
    }

    [Fact]
    public async Task AnOptionTheOperationDoesNotTakeIsRefusedBeforeAnythingIsShown()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var error = Assert.Throws<TableProException>(
            () => database.Session.PlanMaintenance(
                MaintenanceOperation.Vacuum,
                new Dictionary<string, string> { ["mode"] = "QUICK" },
                new MaintenanceTargetArg(null, null, null)));

        Assert.Equal("catalog.invalid_option", error.Code);
    }

    [Fact]
    public async Task AnOperationTheEngineDoesNotOfferIsRefused()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var error = Assert.Throws<TableProException>(
            () => database.Session.PlanMaintenance(
                MaintenanceOperation.Optimize,
                new Dictionary<string, string>(),
                new MaintenanceTargetArg(null, null, "people")));

        Assert.Equal("catalog.unsupported", error.Code);
    }
}
