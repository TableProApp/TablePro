namespace TablePro.Interop.Tests;

public sealed class ServerSettingsTests
{
    [Fact]
    public async Task AnEngineWithNoSettingsOffersNeitherList()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var support = database.Session.ServerSettingsSupport();

        Assert.False(support.Variables);
        Assert.False(support.Status);
    }

    [Fact]
    public async Task AnEngineWithNoSettingsRefusesTheVariablesRead()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();

        var error = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.ServerVariablesAsync(cancellationToken));

        Assert.Equal("settings.unsupported", error.Code);
    }

    [Fact]
    public async Task AnEngineWithNoSettingsRefusesTheStatusRead()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();

        var error = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.ServerStatusAsync(cancellationToken));

        Assert.Equal("settings.unsupported", error.Code);
    }
}