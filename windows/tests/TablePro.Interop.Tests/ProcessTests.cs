namespace TablePro.Interop.Tests;

public sealed class ProcessTests
{
    private static readonly ServerProcessInfo Listed = new(
        1, 0, "key", "statement", "app", null, null, null, null, null, null, 0, "SELECT 1", ProcessActivity.Running, [ProcessAction.Terminate]);

    [Fact]
    public async Task AnEngineWithNoSessionListOffersNoActionAndRefusesEveryCall()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();

        Assert.Empty(database.Session.ServerProcessActions());
        var read = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.ServerProcessesAsync(cancellationToken));
        var plan = Assert.Throws<TableProException>(
            () => database.Session.PlanProcessAction(ProcessAction.Terminate, Listed));

        Assert.Equal(("admin.unsupported", "admin.unsupported"), (read.Code, plan.Code));
    }
}
