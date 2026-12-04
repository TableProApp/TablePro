using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SyncHostTests
{
    private readonly FakeSyncApp _app = new();

    [Fact]
    public async Task ASignedInPcOpensTheServiceAtStartWhateverItsProvider()
    {
        _app.Sync = new SyncSettings { Provider = SyncProvider.TableProSync, ServiceAccount = "service-1" };
        using var syncing = new SyncHost(_app);
        var offApp = new FakeSyncApp();
        using var off = new SyncHost(offApp);

        syncing.Start();
        off.Start();
        await syncing.GetEngineAsync();
        await off.GetEngineAsync();

        var configuration = Assert.Single(_app.Configurations);
        Assert.Equal(SyncProvider.TableProSync, configuration.Provider);
        Assert.Equal("service-1", configuration.ServiceAccount);
        Assert.Equal(5_000, Assert.Single(_app.Opened).HistoryWindow);
        // Off a provider the service runs the team scopes alone, so team changes and approvals arrive with no page open.
        Assert.Equal(SyncProvider.Off, Assert.Single(offApp.Configurations).Provider);
    }

    [Fact]
    public void ASignedOutPcOpensTheServiceAtStartOnlyOnTableProSync()
    {
        var offApp = new FakeSyncApp { SignIn = null };
        using var off = new SyncHost(offApp);
        var syncingApp = new FakeSyncApp { SignIn = null, Sync = new SyncSettings { Provider = SyncProvider.TableProSync } };
        using var syncing = new SyncHost(syncingApp);

        off.Start();
        syncing.Start();

        Assert.Empty(offApp.Configurations);
        Assert.Single(syncingApp.Configurations);
    }

    [Fact]
    public async Task ASignInOnAnOffPcOpensTheServiceForItsTeams()
    {
        _app.SignIn = null;
        using var host = new SyncHost(_app);
        host.Start();
        var beforeSignIn = _app.Opened.Count;

        _app.SignIn = "account-1";
        host.SignInChanged();
        await host.GetEngineAsync();

        Assert.Equal(0, beforeSignIn);
        Assert.Equal(SyncProvider.Off, Assert.Single(_app.Configurations).Provider);
    }

    [Fact]
    public async Task TheKindsTheSwitchesLeaveOutReachTheOpenAndEachChange()
    {
        _app.Sync = new SyncSettings { SavedQueries = false };
        using var host = new SyncHost(_app);
        host.Start();
        var engine = (FakeSyncEngine)(await host.GetEngineAsync())!;

        _app.Sync = _app.Sync.WithConnections(false);
        await host.ApplyCategoriesAsync();

        Assert.Equal(["saved_query", "saved_query_folder"], _app.Configurations[0].Categories.OffKinds);
        Assert.Equal(
            "categories connection,connection_project,ssh_profile,credential_profile,saved_query,saved_query_folder"
            + " passwords False",
            Assert.Single(engine.Calls));
    }

    [Fact]
    public async Task ASignInChangeClosesTheServiceAndOpensItAgain()
    {
        using var host = new SyncHost(_app);
        host.Start();
        var first = (FakeSyncEngine)(await host.GetEngineAsync())!;

        _app.SignIn = "account-2";
        host.SignInChanged();
        var second = await host.GetEngineAsync();

        Assert.True(first.IsDisposed);
        Assert.NotSame(first, second);
        Assert.Equal(2, _app.Opened.Count);
    }

    // E2E F2 on Windows: the quit ended the process under a pass it woke, inside a commit, and the next launch read the
    // state file as restored and asked Move my data or Start empty. The quit waits for every service to close.
    [Fact]
    public async Task TheQuitReturnsOnceTheOpenServiceAndOneALeaseKeptHaveClosed()
    {
        using var host = new SyncHost(_app);
        host.Start();
        var first = (FakeSyncEngine)(await host.GetEngineAsync())!;
        using var lease = await host.LeaseAsync();
        _app.SignIn = "account-2";
        host.SignInChanged();
        var second = (FakeSyncEngine)(await host.GetEngineAsync())!;
        var closing = new TaskCompletionSource();
        first.Closing = closing.Task;
        second.Closing = closing.Task;

        var quit = host.CloseAsync();
        var waited = !quit.IsCompleted && !first.IsDisposed && !second.IsDisposed;
        closing.SetResult();
        await quit;

        Assert.True(waited);
        Assert.True(first.IsClosed && first.IsDisposed);
        Assert.True(second.IsClosed && second.IsDisposed);
    }

    [Fact]
    public async Task AServiceAnOpenBringsAfterTheQuitHasClosedWhenTheQuitReturns()
    {
        var opening = new TaskCompletionSource();
        _app.Opening = opening.Task;
        using var host = new SyncHost(_app);
        host.Start();

        var quit = host.CloseAsync();
        var waited = !quit.IsCompleted;
        opening.SetResult();
        await quit;

        Assert.True(waited);
        var engine = Assert.Single(_app.Opened);
        Assert.True(engine.IsClosed && engine.IsDisposed);
    }

    [Fact]
    public async Task TheQuitWaitsForTheServiceOfAnOpenASignInChangeOvertook()
    {
        var opening = new TaskCompletionSource();
        _app.Opening = opening.Task;
        using var host = new SyncHost(_app);
        host.Start();
        _app.Opening = null;
        _app.SignIn = "account-2";
        host.SignInChanged();
        await host.GetEngineAsync();

        var quit = host.CloseAsync();
        var waited = !quit.IsCompleted;
        opening.SetResult();
        await quit;

        Assert.True(waited);
        Assert.Equal(2, _app.Opened.Count);
        Assert.All(_app.Opened, engine => Assert.True(engine.IsClosed && engine.IsDisposed));
    }

    [Fact]
    public async Task ALeaseKeepsTheServiceOfASignInThatEndedUntilItIsReleased()
    {
        using var host = new SyncHost(_app);
        host.Start();
        var first = (FakeSyncEngine)(await host.GetEngineAsync())!;
        var lease = await host.LeaseAsync();

        _app.SignIn = "account-2";
        host.SignInChanged();
        var kept = !first.IsDisposed;
        Assert.Same(first.TeamCalls, lease!.Team);
        lease.Dispose();
        lease.Dispose();

        Assert.True(kept);
        Assert.True(first.IsDisposed);
        Assert.NotSame(first, await host.GetEngineAsync());
    }

    [Fact]
    public async Task AnOpenASignInOvertookWhileItWaitedToOpenNeverReachesTheCore()
    {
        var ready = new TaskCompletionSource();
        _app.BeforeOpen = ready.Task;
        using var host = new SyncHost(_app);
        host.Start();
        var first = host.GetEngineAsync();

        _app.SignIn = "account-2";
        host.SignInChanged();
        var second = host.GetEngineAsync();
        ready.SetResult();
        await first;
        var opened = await second;

        Assert.Single(_app.Configurations);
        Assert.Same(Assert.Single(_app.Opened), opened);
    }

    [Fact]
    public void ASignOutOpensNothingThatWasNeitherOpenNorWanted()
    {
        _app.SignIn = null;
        using var host = new SyncHost(_app);
        host.Start();

        host.SignInChanged();

        Assert.Empty(_app.Opened);
        Assert.Null(host.Status);
        Assert.Null(host.Keys);
    }

    [Fact]
    public async Task AnUploadWaitsForTheAccountsKeysAndLeavesThePcOff()
    {
        _app.Prepare = engine => engine.KeysState = new KeyState.NeedsApproval(null);
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-1");

        var needs = Assert.IsType<UploadOutcome.NeedsKeys>(outcome);
        Assert.IsType<KeyState.NeedsApproval>(needs.State);
        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
        Assert.Empty(Assert.Single(_app.Opened).Calls);
        Assert.Equal(UploadKeysStep.ApproveThisPc, UploadKeys.StepFor(needs.State));
    }

    [Fact]
    public async Task AnUploadConfirmedUnderAnotherSignInGoesNowhere()
    {
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-0");

        Assert.Equal(new UploadOutcome.Refused(SyncRefusal.SignInChanged), outcome);
        Assert.Empty(Assert.Single(_app.Opened).Calls);
    }

    [Fact]
    public async Task AnApprovedUploadKeepsTableProSyncAndOpensAgainWithIt()
    {
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-1");

        Assert.Same(UploadOutcome.Uploaded.Instance, outcome);
        Assert.Equal(SyncProvider.TableProSync, _app.Sync.Provider);
        Assert.Equal(
            [SyncProvider.Off, SyncProvider.TableProSync],
            _app.Configurations.Select(configuration => configuration.Provider));
        var (first, second) = (_app.Opened[0], _app.Opened[1]);
        Assert.Equal(["choose TableProSync"], first.Calls);
        Assert.True(first.IsDisposed);
        Assert.Equal(["pass Person"], second.Calls);
        Assert.False(host.IsMoving);
    }

    [Fact]
    public async Task AServerThatKeepsNoPersonalDataRefusesTheUpload()
    {
        _app.Prepare = engine => engine.Scopes = [new SyncScopeStatus("personal", true, false, null, null)];
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-1");

        Assert.Equal(new UploadOutcome.Refused(SyncRefusal.ServerRefusesPersonalSync), outcome);
        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
    }

    [Fact]
    public async Task AnUploadWaitsForAnotherAccountsChoice()
    {
        _app.Prepare = engine => engine.Choice = new NewIdentityPlan(0, "account-0");
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-1");

        Assert.Equal(new UploadOutcome.Refused(SyncRefusal.AccountChoicePending), outcome);
        Assert.Empty(Assert.Single(_app.Opened).Calls);
    }

    [Fact]
    public async Task AFailedUploadSaysWhyAndLeavesThePcOff()
    {
        _app.Prepare = engine => engine.ChooseFails = SyncErrors.Of("sync.network");
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-1");

        Assert.Equal("sync.network", Assert.IsType<UploadOutcome.Failed>(outcome).Error.Code);
        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
        Assert.Single(_app.Opened);
    }

    [Fact]
    public async Task AServiceThatDidNotOpenSaysWhyAndTheNextUseTriesAgain()
    {
        _app.OpenFails = SyncErrors.Of("sync.device_store.unavailable");
        using var host = new SyncHost(_app);
        host.Start();

        var outcome = await host.UploadAsync("account-1");
        _app.OpenFails = null;
        var opened = await host.GetEngineAsync();

        Assert.Equal("sync.device_store.unavailable", Assert.IsType<UploadOutcome.Failed>(outcome).Error.Code);
        Assert.NotNull(opened);
        Assert.Null(host.OpenFailure);
        // The open at start and the upload's each tried, and each failure went to the log.
        Assert.Equal(["open: sync.device_store.unavailable", "open: sync.device_store.unavailable"], _app.Notes);
    }

    [Fact]
    public async Task TurningOffIsKeptAtOnceAndTheServiceOpensAgainOff()
    {
        _app.Sync = new SyncSettings { Provider = SyncProvider.TableProSync };
        using var host = new SyncHost(_app);
        host.Start();
        var first = (FakeSyncEngine)(await host.GetEngineAsync())!;

        await host.TurnOffAsync();

        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
        Assert.Equal(["choose Off"], first.Calls);
        Assert.True(first.IsDisposed);
        Assert.Equal(SyncProvider.Off, _app.Configurations[^1].Provider);
    }

    [Fact]
    public async Task APolicyThatTakesTableProSyncAwayTurnsItOffAndRefusesTheUpload()
    {
        _app.Sync = new SyncSettings { Provider = SyncProvider.TableProSync };
        using var host = new SyncHost(_app);
        host.Start();
        var first = (FakeSyncEngine)(await host.GetEngineAsync())!;

        await host.FollowPolicyAsync();
        var kept = _app.Sync.Provider;
        _app.SyncChoices = new PersonalSyncChoices([SyncProvider.Off], SyncProvider.Off, true);
        await host.FollowPolicyAsync();
        var upload = await host.UploadAsync("account-1");

        Assert.Equal(SyncProvider.TableProSync, kept);
        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
        Assert.Equal(["choose Off"], first.Calls);
        Assert.Equal(new UploadOutcome.Refused(SyncRefusal.ManagedPolicy), upload);
    }

    [Fact]
    public async Task APolicyThatTakesTableProSyncAwayDuringTheUploadTurnsItOffOnceTheUploadEnds()
    {
        SyncHost? host = null;
        var opens = 0;
        _app.Prepare = opened =>
        {
            if (++opens == 2)
            {
                _app.SyncChoices = new PersonalSyncChoices([SyncProvider.Off], SyncProvider.Off, true);
                _ = host!.FollowPolicyAsync();
            }
        };
        using var created = new SyncHost(_app);
        host = created;
        host.Start();

        var outcome = await host.UploadAsync("account-1");

        Assert.Equal(UploadOutcome.Uploaded.Instance, outcome);
        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
    }

    [Fact]
    public async Task APolicyThatRequiresTableProSyncLeavesAPcThatIsOffWaitingForTheUpload()
    {
        _app.SyncChoices = new PersonalSyncChoices([SyncProvider.TableProSync], SyncProvider.TableProSync, true);
        using var host = new SyncHost(_app);
        host.Start();

        await host.FollowPolicyAsync();

        // The service opens at launch for Team Library (#4735), never with TablePro Sync as the provider.
        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
        Assert.DoesNotContain(_app.Configurations, configuration => configuration.Provider == SyncProvider.TableProSync);
    }

    [Fact]
    public async Task AnotherAccountsChoiceIsReadAndTheSignInTheStateFileFollowsIsKept()
    {
        _app.Prepare = engine =>
        {
            engine.ServiceAccount = "service-1";
            engine.Choice = new NewIdentityPlan(4, "account-2");
        };
        using var host = new SyncHost(_app);
        host.Start();

        await host.GetEngineAsync();
        var plan = host.AccountChoice;
        await host.ChooseForNewIdentityAsync(NewIdentityChoice.StartEmpty, plan!);

        Assert.Equal(new NewIdentityPlan(4, "account-2"), plan);
        Assert.Null(host.AccountChoice);
        Assert.Equal("account-2", _app.Sync.ServiceAccount);
        Assert.Equal(["new identity StartEmpty account-2", "pass Person"], _app.Opened[0].Calls);
    }

    [Fact]
    public async Task AnAnswerForAnAccountThatChangedIsRefusedAndTheChoiceReadAgain()
    {
        _app.Prepare = engine => engine.Choice = new NewIdentityPlan(4, "account-3");
        using var host = new SyncHost(_app);
        host.Start();
        await host.GetEngineAsync();

        var refused = await Assert.ThrowsAsync<TableProException>(
            () => host.ChooseForNewIdentityAsync(NewIdentityChoice.MoveMyData, new NewIdentityPlan(4, "account-2")));

        Assert.Equal("sync.changed", refused.Code);
        Assert.Equal("account-3", host.AccountChoice?.Account);
    }

    [Fact]
    public async Task TurningOffWhileAnOpenRunsDropsItAndOpensAgainOff()
    {
        // Its continuation runs inside SetResult, so what the open does on landing has happened when it returns.
        var opening = new TaskCompletionSource<ISyncEngine>();
        var app = new SlowOpenApp(opening.Task) { Sync = new SyncSettings { Provider = SyncProvider.TableProSync } };
        using var host = new SyncHost(app);
        host.Start();

        var off = host.TurnOffAsync();
        var first = new FakeSyncEngine();
        opening.SetResult(first);
        await off;
        await host.GetEngineAsync();

        Assert.True(first.IsDisposed);
        Assert.Equal(
            [SyncProvider.TableProSync, SyncProvider.Off],
            app.Configurations.Select(configuration => configuration.Provider));
    }

    [Fact]
    public async Task ASwitchChangedWhileTheOpenRanReachesTheService()
    {
        // Its continuation runs inside SetResult, so what the open does on landing has happened when it returns.
        var opening = new TaskCompletionSource<ISyncEngine>();
        var app = new SlowOpenApp(opening.Task) { Sync = new SyncSettings { Provider = SyncProvider.TableProSync } };
        using var host = new SyncHost(app);
        host.Start();

        app.Sync = app.Sync with { SavedQueries = false };
        await host.ApplyCategoriesAsync();
        var engine = new FakeSyncEngine();
        opening.SetResult(engine);
        await host.GetEngineAsync();
        await host.ApplyCategoriesAsync();

        Assert.Contains("categories saved_query,saved_query_folder passwords True", engine.Calls);
    }

    [Fact]
    public async Task AnUploadARestartCutShortIsKeptOnceItArrived()
    {
        _app.Prepare = engine => engine.OpenUpload = _app.Opened.Count == 0 ? true : null;
        using var host = new SyncHost(_app);
        host.Start();

        await host.GetEngineAsync();
        var reopened = await host.GetEngineAsync();

        Assert.Equal(SyncProvider.TableProSync, _app.Sync.Provider);
        Assert.Equal(2, _app.Opened.Count);
        Assert.Same(_app.Opened[1], reopened);
    }

    [Fact]
    public async Task AnUploadARestartCutShortStaysOffUnderAPolicyThatTookTableProSyncAway()
    {
        _app.SyncChoices = new PersonalSyncChoices([SyncProvider.Off], SyncProvider.Off, true);
        _app.Prepare = engine => engine.OpenUpload = true;
        using var host = new SyncHost(_app);
        host.Start();

        await host.GetEngineAsync();

        Assert.Equal(SyncProvider.Off, _app.Sync.Provider);
        Assert.Single(_app.Opened);
    }

    [Fact]
    public async Task AFailedPassIsSaidAndLogged()
    {
        _app.Prepare = engine => engine.PassFails = SyncErrors.Of("sync.rate_limited");
        using var host = new SyncHost(_app);
        host.Start();

        var failure = await host.SyncNowAsync();

        Assert.Equal("sync.rate_limited", failure?.Code);
        Assert.Equal(["sync now: sync.rate_limited"], _app.Notes);
    }

    // The core's scheduler runs the pass, so a retry delay the server named holds it.
    [Fact]
    public async Task ComingToTheFrontAndTheNetworkWakeTheOpenServiceAndRunNoPassThemselves()
    {
        using var host = new SyncHost(_app);
        host.Wake(SyncPassReason.Foreground);
        host.Start();
        var engine = (FakeSyncEngine)(await host.GetEngineAsync())!;

        host.Wake(SyncPassReason.Foreground);
        host.Wake(SyncPassReason.NetworkBack);

        Assert.Equal(["wake Foreground", "wake NetworkBack"], engine.Calls);
    }

    [Fact]
    public async Task AKeysChangeIsReadAgain()
    {
        using var host = new SyncHost(_app);
        host.Start();
        var engine = (FakeSyncEngine)(await host.GetEngineAsync())!;
        var changed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        host.Changed += (_, _) =>
        {
            if (host.Keys is KeyState.Locked)
            {
                changed.TrySetResult();
            }
        };

        engine.KeysState = new KeyState.Locked(SyncLockCause.DeviceRemoved);
        engine.Raise(SyncChanges.Keys);
        await changed.Task.WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);

        Assert.Equal(new KeyState.Locked(SyncLockCause.DeviceRemoved), host.Keys);
    }

    [Fact]
    public async Task TheApprovalsAreReadAgainAfterTheirSignalAnOpenAndAClose()
    {
        using var host = new SyncHost(_app);
        var signals = 0;
        host.ApprovalsChanged += (_, _) => signals++;
        host.Start();
        var engine = (FakeSyncEngine)(await host.GetEngineAsync())!;
        var opened = signals;
        var signalled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        host.ApprovalsChanged += (_, _) => signalled.TrySetResult();

        engine.Raise(SyncChanges.Status | SyncChanges.Approvals);
        await signalled.Task.WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);
        var afterSignal = signals;
        var shown = host.Approvals;
        _app.SignIn = "account-2";
        host.SignInChanged();

        Assert.Same(engine, shown);
        Assert.Equal(1, opened);
        Assert.Equal(2, afterSignal);
        Assert.True(signals >= 3);
    }

    // The first open waits on the test; any later one opens at once.
    private sealed class SlowOpenApp(Task<ISyncEngine> first) : ISyncHostApp
    {
        private readonly List<SyncConfiguration> _configurations = [];

        public SyncSettings Sync { get; set; } = new();

        public int? HistoryWindow => null;

        public string? SignIn => "session-1";

        public PersonalSyncChoices SyncChoices => PersonalSyncChoices.Unrestricted;

        public IReadOnlyList<SyncConfiguration> Configurations => _configurations;

        public void UpdateSync(Func<SyncSettings, SyncSettings> change) => Sync = change(Sync);

        public Task BeforeOpenAsync() => Task.CompletedTask;

        public Task<ISyncEngine> OpenAsync(SyncConfiguration configuration)
        {
            _configurations.Add(configuration);
            return _configurations.Count == 1 ? first : Task.FromResult<ISyncEngine>(new FakeSyncEngine());
        }

        public void Note(string what, CoreError failure)
        {
        }
    }
}
