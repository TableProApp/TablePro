namespace TablePro.Interop.Tests;

// The registry's values through the core's one rule for every app (core ADR 0055, PersonalSyncProvider).
public sealed class ManagedPolicyTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-policy-").FullName;
    private readonly TableProCore _core = TableProCore.Create(new HostConfiguration("test"), new MemorySecretStore());

    public void Dispose()
    {
        _core.Dispose();
        Directory.Delete(_directory, recursive: true);
    }

    [Fact]
    public void NoValuesLeaveBothProvidersAndOneEntryForcesIt()
    {
        var free = ManagedPolicy.None.SyncChoices();
        var forced = new ManagedPolicy(PersonalSyncProvider: ["tablepro-sync"]).SyncChoices();
        var two = new ManagedPolicy(PersonalSyncProvider: ["off", "tablepro-sync", "icloud", "carrier-pigeon"]).SyncChoices();

        Assert.Equal([SyncProvider.Off, SyncProvider.TableProSync], free.Providers);
        Assert.False(free.Locked);
        Assert.Equal([SyncProvider.TableProSync], forced.Providers);
        Assert.Equal(SyncProvider.TableProSync, forced.Forced);
        Assert.True(forced.Locked);
        Assert.Equal([SyncProvider.Off, SyncProvider.TableProSync], two.Providers);
        Assert.Null(two.Forced);
        Assert.False(two.Locked);
    }

    [Fact]
    public void ARefusedSourceLeavesNoProviderAndTakesTableProSyncAway()
    {
        var choices = ManagedPolicy.Refused.SyncChoices();

        Assert.Empty(choices.Providers);
        Assert.True(choices.Locked);
        Assert.Equal(SyncProvider.Off, ManagedPolicy.Refused.SettledProvider(SyncProvider.TableProSync, true));
    }

    [Fact]
    public void AProviderTakenAwayGoesOffAndAServerWithoutPersonalSyncMovesNothingElse()
    {
        var onlyOff = new ManagedPolicy(PersonalSyncProvider: ["off"]);

        Assert.Equal(SyncProvider.Off, onlyOff.SettledProvider(SyncProvider.TableProSync, true));
        Assert.Equal(SyncProvider.TableProSync, ManagedPolicy.None.SettledProvider(SyncProvider.TableProSync, true));
        Assert.Equal(SyncProvider.Off, ManagedPolicy.None.SettledProvider(SyncProvider.TableProSync, false));
    }

    [Fact]
    public async Task AManagedServerIsTheOneTheAccountSignsInToAndNoOtherIsChosen()
    {
        var configuration = new AccountConfiguration(
            "Lab", "1.0.0", "Windows 11", Path.Combine(_directory, "account.json"), "Done", "Unknown")
        {
            MachineGuid = "d3b07384-d113-4ec6-a2f1-6a3f0c2e9b7a",
            Policy = new ManagedPolicy(AccountServerUrl: "https://tablepro.example.com", AllowOtherAccountServers: false),
        };
        using var account = await _core.OpenAccountAsync(configuration, new NoBrowser());

        var server = account.Server;
        var refused = await Assert.ThrowsAsync<TableProException>(
            () => account.ChooseServerAsync(new Uri("https://other.example.com")));
        account.ApplyPolicy(ManagedPolicy.None);

        Assert.Equal(new Uri("https://tablepro.example.com"), server.ApiOrigin);
        Assert.True(server.IsManaged);
        Assert.False(server.OthersAllowed);
        Assert.Equal("account.server_managed", refused.Code);
        Assert.Equal(new Uri("https://tablepro.example.com"), account.Server.ApiOrigin);
    }

    private sealed class NoBrowser : IAccountBrowser
    {
        public Task<bool> OpenAsync(Uri url) => Task.FromResult(false);
    }
}
