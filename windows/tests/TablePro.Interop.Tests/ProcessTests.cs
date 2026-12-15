namespace TablePro.Interop.Tests;

public sealed class ProcessTests
{
    [Fact]
    public async Task AnEngineWithNoProcessListOffersNoAction()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        Assert.Empty(database.Session.ServerProcessActions());
    }

    [Fact]
    public async Task AnEngineWithNoProcessListRefusesTheRead()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();

        var error = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.ServerProcessesAsync(cancellationToken));

        Assert.Equal("admin.unsupported", error.Code);
    }

    [Fact]
    public async Task AnActionIsRefusedBeforeItIsPlanned()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var error = Assert.Throws<TableProException>(
            () => database.Session.PlanProcessAction(ProcessAction.Terminate, 1));

        Assert.Equal("admin.unsupported", error.Code);
    }
}
