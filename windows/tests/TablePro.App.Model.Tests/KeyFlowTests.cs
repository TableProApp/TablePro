using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class KeyFlowTests
{
    private readonly FakeKeyFlows _keys = new();

    private static readonly KeyDevice ThisComputer = new("D-THIS", "row-this", "Desk", "windows", null, true, false);

    private static readonly KeyDevice Laptop =
        new("D-LAPTOP", "row-laptop", "Laptop", "macos", DateTimeOffset.UnixEpoch, false, true);

    private static readonly KeyDevice Phone =
        new("D-PHONE", null, "Phone", "ios", DateTimeOffset.UnixEpoch.AddDays(1), false, false);

    private Task<IKeyFlows> Flows() => Task.FromResult<IKeyFlows>(_keys);

    [Fact]
    public async Task SetUpShowsTheKeyThenChecksTwoGroupsBeforeAnythingGoesUp()
    {
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.SetUp, Flows);

        await flow.StartAsync();
        var groups = flow.Groups;
        var check = flow.Check;
        await flow.AdvanceAsync();
        flow.SetTyped(0, " cccc ");
        var before = flow.CanContinue;
        flow.SetTyped(1, "KKKK");
        await flow.AdvanceAsync();

        Assert.Equal(14, groups.Count);
        Assert.Equal([2, 9], check);
        Assert.False(before);
        Assert.Equal(RecoveryKeyStep.Done, flow.Step);
        Assert.Empty(flow.Groups);
        Assert.Equal(["begin genesis", "finish genesis DRAFT cccc,KKKK"], _keys.Calls);
    }

    [Fact]
    public async Task AGroupTypedWrongStaysOnTheCheckWithTheCoresWords()
    {
        _keys.Fails["finish genesis"] = SyncErrors.Of("sync.typed_back_wrong");
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.SetUp, Flows);
        await flow.StartAsync();
        await flow.AdvanceAsync();
        flow.SetTyped(0, "XXXX");
        flow.SetTyped(1, "YYYY");

        await flow.AdvanceAsync();

        Assert.Equal(RecoveryKeyStep.TypeBack, flow.Step);
        Assert.Equal("sync.typed_back_wrong", flow.Failure?.Code);
        Assert.True(flow.HasKey);
    }

    [Fact]
    public async Task AnotherDevicesSetUpWinsAndThisOneAsksForApproval()
    {
        _keys.Genesis = GenesisOutcome.AnotherDeviceWon;
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.SetUp, Flows);
        await flow.StartAsync();
        await flow.AdvanceAsync();
        flow.SetTyped(0, "CCCC");
        flow.SetTyped(1, "KKKK");

        await flow.AdvanceAsync();

        Assert.Equal(RecoveryKeyStep.AnotherDeviceWon, flow.Step);
    }

    [Fact]
    public async Task ReplacingKeepsOnlyComparedDevicesAndThisComputer()
    {
        _keys.Reviewed =
        [
            new ReviewedDevice(ThisComputer, true, false),
            new ReviewedDevice(Laptop, true, true),
            new ReviewedDevice(Phone, true, false),
        ];
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.Replace, Flows) { CurrentKey = " OLD-KEY " };

        await flow.AdvanceAsync();
        var step = flow.Step;
        flow.SetKeep(_keys.Reviewed[2], true);
        await flow.AdvanceAsync();
        await flow.AdvanceAsync();
        flow.SetTyped(0, "CCCC");
        flow.SetTyped(1, "KKKK");
        await flow.AdvanceAsync();

        Assert.Equal(RecoveryKeyStep.ChooseDevices, step);
        Assert.False(RecoveryKeyFlow.CanKeep(_keys.Reviewed[0]));
        Assert.False(RecoveryKeyFlow.CanKeep(_keys.Reviewed[2]));
        Assert.Equal(
            ["begin replace OLD-KEY", "finish replace DRAFT CCCC,KKKK keep D-LAPTOP"],
            _keys.Calls);
        Assert.Equal(RecoveryKeyStep.Done, flow.Step);
    }

    [Fact]
    public async Task AClosedDialogDropsItsDraftInTheCore()
    {
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.SetUp, Flows);
        await flow.StartAsync();

        await flow.DiscardAsync();

        Assert.Equal(["begin genesis", "discard DRAFT"], _keys.Calls);
        Assert.Empty(flow.Groups);
    }

    [Fact]
    public async Task RecoveringClearsTheKeyAndSaysWhenItIsNotTheAccounts()
    {
        var wrong = new RecoverFlow(Flows) { RecoveryKey = "nope" };
        _keys.Fails["recover"] = SyncErrors.Of("keys.recovery_key");
        await wrong.RecoverAsync();
        var right = new RecoverFlow(Flows) { RecoveryKey = FakeKeyFlows.Key };
        await right.RecoverAsync();

        Assert.Equal("keys.recovery_key", wrong.Failure?.Code);
        Assert.False(wrong.IsDone);
        Assert.True(right.IsDone);
        Assert.Empty(right.RecoveryKey);
    }

    [Fact]
    public async Task ANewDeviceShowsTheWordsAndEndsApproved()
    {
        _keys.Sessions.Enqueue(Session(ApprovalPhase.Open.Instance));
        _keys.Sessions.Enqueue(Session(new ApprovalPhase.Compare(["apple", "river", "stone", "cloud", "lamp"])));
        _keys.Sessions.Enqueue(Session(ApprovalPhase.Approved.Instance));
        var polled = new ManualClock();
        using var flow = new ApprovalFlow(Flows, polled.DelayAsync);

        await flow.StartAsync();
        var waiting = flow.Step;
        await polled.TickAsync();
        var words = flow.Words;
        await flow.WordsMatchAsync();

        Assert.Equal(ApprovalStep.Waiting, waiting);
        Assert.Equal(["apple", "river", "stone", "cloud", "lamp"], words);
        Assert.Equal(ApprovalStep.Approved, flow.Step);
        Assert.Empty(flow.Words);
        Assert.Equal(["request approval", "session REQ-NEW", "session REQ-NEW", "confirm REQ-NEW"], _keys.Calls);
    }

    [Fact]
    public async Task WordsThatDifferEndTheSessionAndAClosedOneIsNotCancelledAgain()
    {
        _keys.Sessions.Enqueue(Session(new ApprovalPhase.Compare(["a", "b", "c", "d", "e"])));
        using var flow = new ApprovalFlow(Flows, new ManualClock().DelayAsync, "REQ-OPEN");

        await flow.StartAsync();
        await flow.WordsDifferAsync();
        await flow.CloseAsync();

        Assert.Equal(ApprovalStep.Cancelled, flow.Step);
        Assert.Equal(ApprovalEnd.Mismatch, flow.EndReason);
        Assert.Equal(["session REQ-OPEN", "differ REQ-OPEN", "session REQ-OPEN"], _keys.Calls);
    }

    [Fact]
    public async Task ClosingARunningSessionCancelsItForTheOtherDeviceToo()
    {
        _keys.Sessions.Enqueue(Session(ApprovalPhase.Chosen.Instance));
        var picked = new ApprovalRequest(
            "REQ-9", "row-9", "Tablet", "ios", DateTimeOffset.UnixEpoch, DateTimeOffset.UnixEpoch.AddMinutes(10));
        using var flow = new ApprovalFlow(Flows, new ManualClock().DelayAsync, picked);

        var reviewing = flow.Step;
        await flow.ApproveAsync();
        await flow.CloseAsync();

        Assert.Equal(ApprovalStep.Reviewing, reviewing);
        Assert.Equal(ApprovalStep.Cancelled, flow.Step);
        Assert.Equal(["choose REQ-9", "cancel REQ-9", "session REQ-9"], _keys.Calls);
        Assert.False(flow.TakenBack);
    }

    [Fact]
    public async Task ARemovalReviewsDevicesAndTeammatesThenSendsTheSeatsFirst()
    {
        var teammate = new ReviewedMember("team_a", "Data", "ACC-2", "Ana", null, false, 3);
        var self = new ReviewedMember("team_a", "Data", "ACC-1", "Me", null, true, 3);
        _keys.Reviewed = [new ReviewedDevice(ThisComputer, true, false), new ReviewedDevice(Laptop, true, true)];
        _keys.Members = [self, teammate];
        var flow = new RemovalFlow(Phone, Flows) { RecoveryKey = FakeKeyFlows.Key };

        await flow.AdvanceAsync();
        flow.SetRemoving(teammate, true);
        flow.SetRemoving(self, true);
        await flow.AdvanceAsync();
        var seats = flow.Step;
        var visit = flow.TeamsToVisit;
        await flow.AdvanceAsync();

        Assert.Equal(RemovalStep.Seats, seats);
        Assert.Equal("team_a", Assert.Single(visit).Team);
        Assert.Equal(RemovalStep.Done, flow.Step);
        Assert.Equal(
            [$"begin removal {FakeKeyFlows.Key} D-PHONE", "finish removal REVIEW keep D-LAPTOP remove ACC-2"],
            _keys.Calls);
    }

    [Fact]
    public async Task AFailedRotationAsksForTheRecoveryKeyAgainAndKeepsTheChoices()
    {
        var teammate = new ReviewedMember("team_a", "Data", "ACC-2", "Ana", null, false, 3);
        _keys.Reviewed = [new ReviewedDevice(Laptop, false, true)];
        _keys.Members = [teammate];
        var flow = new RemovalFlow(Phone, Flows) { RecoveryKey = FakeKeyFlows.Key };
        await flow.AdvanceAsync();
        flow.SetKeep(_keys.Reviewed[0], true);
        _keys.Fails["finish removal"] = SyncErrors.Of("sync.network");

        await flow.AdvanceAsync();
        var failed = (flow.Step, flow.FailedRotation, flow.Failure?.Code);
        flow.RecoveryKey = FakeKeyFlows.Key;
        await flow.AdvanceAsync();

        Assert.Equal((RemovalStep.EnterKey, true, "sync.network"), failed);
        Assert.Equal(RemovalStep.Review, flow.Step);
        Assert.True(flow.Keeps(_keys.Reviewed[0]));
    }

    // A confirmation that timed out is never asked again here.
    private static Task<bool> NeverAgain() => Task.FromResult(false);

    [Fact]
    public async Task TheDeviceRowGoesBehindAStepUpThatRunsOnceThenTheCallAgain()
    {
        var challenge = new StepUpChallenge(["phr"], TimeSpan.FromMinutes(5));
        var failure = SyncErrors.Of("sync.step_up_required") with { StepUp = challenge };
        _keys.Fails["remove row"] = failure;
        var asked = new List<StepUpChallenge>();
        var page = new AccountKeysPage(Flows, new StepUpRetry(seen =>
        {
            asked.Add(seen);
            return Task.CompletedTask;
        }));

        var removed = await page.RemoveRowAsync(Laptop, NeverAgain);
        var gone = await page.RemoveRowAsync(Phone, NeverAgain);

        Assert.Null(removed);
        Assert.Null(gone);
        Assert.Equal([challenge], asked);
        Assert.Equal(["remove row row-laptop", "remove row row-laptop"], _keys.Calls);
    }

    // F39: a computer whose account's key records no pass had read showed "Checking your keys" for good.
    [Fact]
    public async Task OpeningThePageRunsAPassThatEndsTheUnknownState()
    {
        _keys.State = KeyState.Unknown.Instance;
        _keys.OnSyncKeys = () => _keys.State = KeyState.NotIncluded.Instance;
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        await page.RefreshAsync();

        Assert.Same(KeyState.NotIncluded.Instance, page.State);
        Assert.Same(KeysPass.Done.Instance, page.Pass);
        Assert.Equal(["key state", "notices", "sync keys", "key state", "notices"], _keys.Calls);
    }

    [Fact]
    public async Task AnUnknownStateAfterAFailedPassEndsInItsFailureWithNoOtherCall()
    {
        _keys.State = KeyState.Unknown.Instance;
        _keys.Fails["sync keys"] = SyncErrors.Of("sync.network");
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        await page.RefreshAsync();

        Assert.Same(KeyState.Unknown.Instance, page.State);
        Assert.Equal("sync.network", Assert.IsType<KeysPass.Failed>(page.Pass).Error.Code);
        Assert.Equal(["key state", "notices", "sync keys"], _keys.Calls);
    }

    [Fact]
    public async Task ACheckAgainThatEndsNoLockSaysItCheckedAndOpeningThePageOrAFailedOneDoesNot()
    {
        _keys.State = new KeyState.Locked(SyncLockCause.UpdateNeeded);
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        await page.RefreshAsync();
        Assert.False(page.CheckedJustNow);

        await page.CheckAgainAsync();
        Assert.True(page.CheckedJustNow);

        _keys.Fails["sync keys"] = SyncErrors.Of("sync.network");
        await page.CheckAgainAsync();
        Assert.False(page.CheckedJustNow);
    }

    [Fact]
    public async Task ThePageShowsTheAccountsOwnAlertsAndLeavesATeamsToItsTeam()
    {
        _keys.Notices =
        [
            new KeyNotice("own-replace", new KeyNoticeKind.OwnRecoveryKeyReplaced()),
            new KeyNotice("teammate-replace", new KeyNoticeKind.RecoveryKeyReplaced("ACC-ANA")),
            new KeyNotice("personal-conflict", new KeyNoticeKind.Conflict("personal")),
            new KeyNotice("team-conflict", new KeyNoticeKind.Conflict("team_01jd")),
            new KeyNotice("history-conflict", new KeyNoticeKind.Conflict("history")),
        ];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        await page.ReloadAsync();
        var shown = page.Notices;
        page.ForgetAccount();

        Assert.Equal(
            [
                new AccountKeyNotice("own-replace", AccountKeyNoticeKind.RecoveryKeyReplaced),
                new AccountKeyNotice("personal-conflict", AccountKeyNoticeKind.Conflict),
                new AccountKeyNotice("history-conflict", AccountKeyNoticeKind.Conflict),
            ],
            shown);
        Assert.Empty(page.Notices);
    }

    [Fact]
    public async Task DismissDropsTheAlertAndReadsThePageAgain()
    {
        _keys.Notices =
        [
            new KeyNotice("own-replace", new KeyNoticeKind.OwnRecoveryKeyReplaced()),
            new KeyNotice("personal-conflict", new KeyNoticeKind.Conflict("personal")),
        ];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        await page.ReloadAsync();
        _keys.Notices = [_keys.Notices[1]];

        var failure = await page.DismissAsync(page.Notices[0]);

        Assert.Null(failure);
        Assert.Contains("dismiss own-replace", _keys.Calls);
        Assert.Equal("personal-conflict", Assert.Single(page.Notices).Id);
    }

    [Fact]
    public async Task ADismissThatFailsKeepsTheAlertAndSaysWhy()
    {
        _keys.Notices = [new KeyNotice("own-replace", new KeyNoticeKind.OwnRecoveryKeyReplaced())];
        _keys.Fails["dismiss"] = SyncErrors.Of("sync.network");
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        await page.ReloadAsync();

        var failure = await page.DismissAsync(page.Notices[0]);

        Assert.Equal("sync.network", failure?.Code);
        Assert.Equal("own-replace", Assert.Single(page.Notices).Id);
    }

    [Fact]
    public async Task ANoticeReadThatFailsKeepsTheAlertsThePageShowed()
    {
        _keys.Notices = [new KeyNotice("own-replace", new KeyNoticeKind.OwnRecoveryKeyReplaced())];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        await page.ReloadAsync();
        _keys.Fails["notices"] = SyncErrors.Of("sync.network");

        await page.ReloadAsync();

        Assert.Equal("own-replace", Assert.Single(page.Notices).Id);
        Assert.Null(page.StateFailure);
    }

    [Fact]
    public async Task TryAgainRunsOneMorePassAndAnUnknownStateAfterItStops()
    {
        _keys.State = KeyState.Unknown.Instance;
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        await page.RefreshAsync();
        await page.RefreshAsync();

        Assert.Same(KeyState.Unknown.Instance, page.State);
        Assert.Same(KeysPass.Done.Instance, page.Pass);
        Assert.Equal(2, _keys.Calls.Count(call => call == "sync keys"));
    }

    // E2E F38: Remove in Settings > Account > Devices sent the account's removal for an account with keys, which the
    // server refused.
    [Fact]
    public async Task ARowOfAnAccountWithKeysGoesTheWayTheKeysPageRemovesOne()
    {
        _keys.Devices = [ThisComputer, Laptop, Phone];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        var held = await page.RouteRemovalAsync("row-laptop", "Device");
        var keyless = await page.RouteRemovalAsync("row-tablet", "Device");

        Assert.Equal(new RowRemoval.KeysHeld(Laptop), held);
        Assert.Same(RowRemoval.NoKeysHeld.Instance, keyless);
        Assert.Null(page.RemovingRow);
        Assert.DoesNotContain(_keys.Calls, call => call.StartsWith("remove row", StringComparison.Ordinal));
    }

    [Fact]
    public async Task AComputerWithoutTheKeysOfAnAccountWithThemRemovesNothing()
    {
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        _keys.State = new KeyState.NeedsApproval(null);
        var waiting = await page.RouteRemovalAsync("row-laptop", "Device");
        _keys.State = new KeyState.Locked(SyncLockCause.LeftOutOfRotation);
        var locked = await page.RouteRemovalAsync("row-laptop", "Device");

        Assert.Same(RowRemoval.NeedsKeys.Instance, waiting);
        Assert.Same(RowRemoval.NeedsKeys.Instance, locked);
        Assert.Equal("account.device_not_approved", KeyErrors.NeedsKeys.Code);
        Assert.DoesNotContain("row key row-laptop", _keys.Calls);
    }

    [Fact]
    public async Task AnAccountWithoutKeysOrAComputerThatCannotTellLeavesTheRowToTheAccount()
    {
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        var routes = new List<RowRemoval>();
        KeyState[] states = [KeyState.NoKeys.Instance, KeyState.Unknown.Instance, KeyState.NoDeviceStore.Instance];
        foreach (var state in states)
        {
            _keys.State = state;
            routes.Add(await page.RouteRemovalAsync("row-laptop", "Device"));
        }

        _keys.Fails["key state"] = SyncErrors.Of("sync.unimplemented");
        routes.Add(await page.RouteRemovalAsync("row-laptop", "Device"));

        Assert.All(routes, route => Assert.Same(RowRemoval.ByAccount.Instance, route));
    }

    [Fact]
    public async Task ARowWhoseKeyDeviceCannotBeReadIsNeverTakenForKeyless()
    {
        _keys.Devices = [ThisComputer, Laptop];
        _keys.Fails["row key"] = SyncErrors.Of("sync.network");
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        var route = await page.RouteRemovalAsync("row-laptop", "Device");

        Assert.Equal("sync.network", Assert.IsType<RowRemoval.Failed>(route).Error.Code);
    }

    [Fact]
    public async Task AKeyDeviceTheServerPutsOnARowBeforeThisComputerPulledItStillGoesWithTheKeyChange()
    {
        var fresh = new KeyDevice("D-NEW", "row-new", "New laptop", "windows", null, false, false);
        _keys.RowKeys["row-new"] = fresh;
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        var route = await page.RouteRemovalAsync("row-new", "Device");

        Assert.Equal(new RowRemoval.KeysHeld(fresh), route);
    }

    [Fact]
    public async Task ARowHoldingNoKeysGoesBehindTheStepUpWithNoReview()
    {
        var challenge = new StepUpChallenge(["phr"], TimeSpan.FromMinutes(5));
        _keys.Fails["remove row"] = SyncErrors.Of("sync.step_up_required") with { StepUp = challenge };
        var asked = new List<StepUpChallenge>();
        var page = new AccountKeysPage(Flows, new StepUpRetry(seen =>
        {
            asked.Add(seen);
            return Task.CompletedTask;
        }));

        var removed = await page.RemoveRowAsync("row-tablet", NeverAgain);

        Assert.Equal(new RowRemoved(null, null), removed);
        Assert.Equal([challenge], asked);
        Assert.Equal(["remove row row-tablet", "remove row row-tablet"], _keys.Calls);
        Assert.Null(page.RemovingRow);
    }

    // F41: a confirmation left open in the browser until the wait ran out read as the network.
    [Fact]
    public async Task AStepUpLeftUnfinishedInTheBrowserAsksAgainAndTryAgainRemovesTheRow()
    {
        var challenge = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge(["phr"], TimeSpan.FromMinutes(5)) };
        _keys.Fails["remove row"] = challenge;
        var stepUps = 0;
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ =>
        {
            stepUps++;
            if (stepUps == 1)
            {
                throw new TableProException(SyncErrors.Of("account.step_up_timed_out"));
            }

            return Task.CompletedTask;
        }));
        var asked = 0;

        var removed = await page.RemoveRowAsync("row-tablet", () =>
        {
            asked++;
            _keys.Fails["remove row"] = challenge;
            return Task.FromResult(true);
        });

        Assert.Equal(new RowRemoved(null, null), removed);
        Assert.Equal(1, asked);
        Assert.Equal(2, stepUps);
        Assert.Equal(["remove row row-tablet", "remove row row-tablet", "remove row row-tablet"], _keys.Calls);
        Assert.Null(page.RemovingRow);
    }

    [Fact]
    public async Task CancelAfterAConfirmationThatTimedOutRemovesNothingAndSaysNothing()
    {
        _keys.Fails["remove row"] = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge(["phr"], TimeSpan.FromMinutes(5)) };
        var page = new AccountKeysPage(
            Flows,
            new StepUpRetry(_ => throw new TableProException(SyncErrors.Of("account.step_up_timed_out"))));

        var removed = await page.RemoveRowAsync("row-tablet", NeverAgain);

        Assert.Equal(KeyErrors.Cancelled.Code, removed.Failure?.Code);
        Assert.Null(removed.Held);
        Assert.Equal(["remove row row-tablet"], _keys.Calls);
        Assert.True(KeyErrors.TimedOut(SyncErrors.Of("account.step_up_timed_out")));
        Assert.False(KeyErrors.TimedOut(KeyErrors.Cancelled));
    }

    [Fact]
    public async Task TryAgainAfterTheAccountChangedRemovesNothingUnderTheNewOne()
    {
        _keys.Fails["remove row"] = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge(["phr"], TimeSpan.FromMinutes(5)) };
        var page = new AccountKeysPage(
            Flows,
            new StepUpRetry(_ => throw new TableProException(SyncErrors.Of("account.step_up_timed_out"))));

        var removed = await page.RemoveRowAsync("row-tablet", () =>
        {
            page.ForgetAccount();
            return Task.FromResult(true);
        });

        Assert.Equal(KeyErrors.Changed.Code, removed.Failure?.Code);
        Assert.Equal(["remove row row-tablet"], _keys.Calls);
    }

    [Fact]
    public async Task ARowApprovedWhileThePersonConfirmedItAsKeylessReturnsItsKeyDeviceAsItGoes()
    {
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        var route = await page.RouteRemovalAsync("row-tablet", "Tablet");
        var approved = new KeyDevice("D-TABLET", "row-tablet", "Tablet", "windows", null, false, false);
        _keys.RowKeys["row-tablet"] = approved;

        var removed = await page.RemoveRowAsync("row-tablet", NeverAgain);

        Assert.Same(RowRemoval.NoKeysHeld.Instance, route);
        Assert.Equal(new RowRemoved(null, approved), removed);
    }

    [Fact]
    public async Task TheKeysPageListsThisComputerFirstAndReadsRequestsOnlyWhenApproved()
    {
        _keys.Devices = [Phone, Laptop, ThisComputer];
        var asked = DateTimeOffset.UnixEpoch;
        _keys.Requests = [new ApprovalRequest("REQ-1", null, "Tablet", "ios", asked, asked.AddMinutes(10))];
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));

        await page.ReloadAsync();
        var devices = page.Devices.Select(device => device.KeyDeviceId).ToList();
        var requests = page.Requests.Count;
        _keys.State = new KeyState.NeedsApproval(null);
        await page.ReloadAsync();

        Assert.Equal(["D-THIS", "D-LAPTOP", "D-PHONE"], devices);
        Assert.Equal(1, requests);
        Assert.Empty(page.Devices);
        Assert.Empty(page.Requests);
        Assert.True(page.ShowsResets);
    }

    [Fact]
    public void ALockedComputerAsksAgainOnlyWhereTheLockLeavesAWayBack()
    {
        Assert.False(AccountKeysPage.CanAskForApproval(SyncLockCause.DeviceRemoved));
        Assert.True(AccountKeysPage.CanAskForApproval(SyncLockCause.OwnAccountReset));
        Assert.False(AccountKeysPage.CanRecover(SyncLockCause.OwnAccountReset));
        Assert.True(AccountKeysPage.CanRecover(SyncLockCause.Unanchored));
    }

    [Fact]
    public async Task AResetIsOfferedByKeyStateAndOnlyItsOwnDeviceFinishesItOnceHeld()
    {
        var now = DateTimeOffset.UnixEpoch.AddDays(8);
        var resets = new ResetKeys(Flows, new StepUpRetry(_ => Task.CompletedTask), () => now);
        _keys.Reset = FakeKeyFlows.Pending("RESET-1", mine: true);
        _keys.Notices =
        [
            new KeyNotice("N-1", new KeyNoticeKind.ResetEnded("RESET-0", ResetState.Cancelled, false)),
            new KeyNotice("N-2", new KeyNoticeKind.DeviceRemoved("D-X")),
        ];

        await resets.LoadAsync();

        Assert.Equal(ResetKind.KeepScopeKeys, resets.OfferedKind);
        Assert.True(resets.CancelsWithoutRecoveryKey);
        Assert.True(resets.CanActivate(resets.Pending!));
        Assert.False(resets.CanActivate(FakeKeyFlows.Pending("RESET-2", mine: false)));
        Assert.Equal(new ResetNotice("N-1", ResetState.Cancelled, null), Assert.Single(resets.Notices));
    }

    [Fact]
    public async Task AResetIsOfferedOnlyWhereItCanStartAndALockANewSignInClearsSaysSo()
    {
        var resets = new ResetKeys(Flows, new StepUpRetry(_ => Task.CompletedTask), () => DateTimeOffset.UnixEpoch);
        var offered = new List<(ResetKind?, bool)>();
        KeyState[] states =
        [
            new KeyState.NeedsApproval(null),
            new KeyState.Locked(SyncLockCause.LeftOutOfRotation),
            new KeyState.Locked(SyncLockCause.OwnAccountReset),
            new KeyState.Locked(SyncLockCause.DeviceRemoved),
            new KeyState.Locked(SyncLockCause.AccountEnded),
            new KeyState.Locked(SyncLockCause.Unanchored),
            new KeyState.Locked(SyncLockCause.PersonalStopped),
            new KeyState.Locked(SyncLockCause.UpdateNeeded),
        ];

        foreach (var state in states)
        {
            _keys.State = state;
            await resets.LoadAsync();
            offered.Add((resets.OfferedKind, resets.ResetsAfterSigningOut));
        }

        Assert.Equal(
            [
                (ResetKind.StartEmpty, false),
                (ResetKind.StartEmpty, false),
                (null, false),
                (null, true),
                (null, true),
                (null, true),
                (null, true),
                (null, false),
            ],
            offered);
    }

    // A pending reset may be an attack, so an update that is due never hides it or its Cancel (core ADR 0051, Key suites).
    [Fact]
    public async Task APendingResetShowsAndCanBeCancelledWhileAnUpdateIsNeeded()
    {
        _keys.State = new KeyState.Locked(SyncLockCause.UpdateNeeded);
        _keys.Reset = FakeKeyFlows.Pending("RESET-1", mine: true);
        var page = new AccountKeysPage(Flows, new StepUpRetry(_ => Task.CompletedTask));
        await page.ReloadAsync();
        var resets = new ResetKeys(Flows, new StepUpRetry(_ => Task.CompletedTask), () => DateTimeOffset.UnixEpoch.AddDays(8));

        await resets.LoadAsync();

        Assert.True(page.ShowsResets);
        Assert.NotNull(resets.Pending);
        Assert.True(resets.CancelsWithoutRecoveryKey);
        Assert.True(resets.CancelsWithRecoveryKey);
        Assert.True(resets.ResetsAfterUpdating);
        Assert.Null(resets.OfferedKind);
        Assert.False(resets.CanActivate(resets.Pending!));
    }

    [Fact]
    public async Task AFinishedResetNamesTheTeamsThatWaitUntilThePageSaysSoOnce()
    {
        var resets = new ResetKeys(Flows, new StepUpRetry(_ => Task.CompletedTask), () => DateTimeOffset.UnixEpoch.AddDays(8));
        _keys.TeamsWaiting = [new TeamWaiting("team_1", "Acme", "sync.seat_required")];

        var activated = await resets.ActivateAsync(FakeKeyFlows.Pending("RESET-1", mine: true));
        var waiting = resets.TeamsWaiting;
        resets.DismissTeamsWaiting();

        Assert.True(activated);
        Assert.Null(resets.Failure);
        Assert.Equal("Acme", Assert.Single(waiting).TeamName);
        Assert.Empty(resets.TeamsWaiting);
    }

    [Fact]
    public async Task TheNoticeOfAResetAfterARestoreAsksForANewRecoveryKey()
    {
        var resets = new ResetKeys(Flows, new StepUpRetry(_ => Task.CompletedTask), () => DateTimeOffset.UnixEpoch);
        _keys.Notices =
        [
            new KeyNotice("N-1", new KeyNoticeKind.ResetEnded("RESET-0", ResetState.Active, true)),
            new KeyNotice("N-2", new KeyNoticeKind.ResetEnded("RESET-1", ResetState.Active, false)),
        ];

        await resets.LoadAsync();

        Assert.Equal([true, false], resets.Notices.Select(notice => notice.ReplaceRecoveryKey));
    }

    [Fact]
    public async Task TheResetProposalNamesTheTeamsOnlyThisAccountConfirmsAndAFailedReadNamesNone()
    {
        _keys.TeamsOnlyYouConfirm = [new ResetTeam("team_1", "Acme")];
        var named = new ResetProposal(ResetKind.KeepScopeKeys, Flows, new StepUpRetry(_ => Task.CompletedTask));
        await named.ReadTeamsAsync();
        _keys.Fails["teams only"] = SyncErrors.Of("sync.network");
        var failed = new ResetProposal(ResetKind.KeepScopeKeys, Flows, new StepUpRetry(_ => Task.CompletedTask));
        await failed.ReadTeamsAsync();

        Assert.Equal("Acme", Assert.Single(named.TeamsOnlyYouConfirm).TeamName);
        Assert.Empty(failed.TeamsOnlyYouConfirm);
        Assert.Equal(ResetProposalStep.Explain, named.Step);
    }

    [Fact]
    public async Task AResetThisComputersLockRefusesSaysToSignOutAndAnyOtherRefusalDoesNot()
    {
        _keys.Fails["begin reset"] = SyncErrors.Of("sync.locked") with
        {
            Sync = new SyncFailure.Locked(SyncLockCause.PersonalStopped),
        };
        var locked = new ResetProposal(ResetKind.StartEmpty, Flows, new StepUpRetry(_ => Task.CompletedTask));
        await locked.BeginAsync();
        _keys.Fails["begin reset"] = SyncErrors.Of("sync.network");
        var offline = new ResetProposal(ResetKind.StartEmpty, Flows, new StepUpRetry(_ => Task.CompletedTask));
        await offline.BeginAsync();

        Assert.Equal(ResetProposalStep.Explain, locked.Step);
        Assert.True(locked.RefusedForLock);
        Assert.False(offline.RefusedForLock);
    }

    [Fact]
    public async Task AResetProposalChecksTheNewKeyAndStepsUpWhenTheServerAsks()
    {
        var challenge = new StepUpChallenge(["phr"], null);
        _keys.Fails["finish reset"] = SyncErrors.Of("sync.step_up_required") with { StepUp = challenge };
        var steppedUp = 0;
        var proposal = new ResetProposal(ResetKind.StartEmpty, Flows, new StepUpRetry(_ =>
        {
            steppedUp++;
            return Task.CompletedTask;
        }));

        await proposal.BeginAsync();
        proposal.ContinueToTypeBack();
        proposal.SetTyped(0, "CCCC");
        proposal.SetTyped(1, "KKKK");
        await proposal.SubmitAsync();

        Assert.Equal(ResetProposalStep.Done, proposal.Step);
        Assert.Equal(1, steppedUp);
        Assert.Equal(
            ["begin reset StartEmpty", "finish reset DRAFT CCCC,KKKK", "finish reset DRAFT CCCC,KKKK"],
            _keys.Calls);
    }

    [Fact]
    public async Task SignOutErasesTheKeysFirstAndAsksWhenItCannot()
    {
        _keys.Fails["sign out"] = SyncErrors.Of("sync.network");
        var answers = new Queue<KeysSignOutAnswer>([KeysSignOutAnswer.TryAgain, KeysSignOutAnswer.Cancel]);
        var asked = 0;

        var first = await KeysSignOut.RunAsync(Flows, () => true, _ =>
        {
            asked++;
            return Task.FromResult(answers.Dequeue());
        });
        _keys.Fails["sign out"] = SyncErrors.Of("sync.network");
        var anyway = await KeysSignOut.RunAsync(Flows, () => true, _ =>
            Task.FromResult(KeysSignOutAnswer.SignOutAnyway));
        var other = await KeysSignOut.RunAsync(Flows, () => false, _ =>
            Task.FromResult(KeysSignOutAnswer.SignOutAnyway));

        Assert.True(first);
        Assert.Equal(1, asked);
        Assert.True(anyway);
        Assert.False(other);
        Assert.Equal(["sign out keys", "sign out keys", "sign out keys"], _keys.Calls);
    }

    [Fact]
    public void AClosedSignInPageAndAClosedServiceReadAsTheirOwnWords()
    {
        Assert.Equal("account.sign_in_canceled", KeyErrors.Of(new OperationCanceledException())?.Code);
        Assert.Equal("sync.changed", KeyErrors.Of(new ObjectDisposedException("service"))?.Code);
        Assert.Null(KeyErrors.Of(new InvalidOperationException()));
    }

    [Fact]
    public async Task AResetActionKeepsItsFailureWhenTheKeysChangeMeanwhile()
    {
        var resets = new ResetKeys(Flows, new StepUpRetry(_ => Task.CompletedTask), () => DateTimeOffset.UnixEpoch);
        var reset = FakeKeyFlows.Pending("RESET-1", mine: true);
        _keys.Fails["activate"] = SyncErrors.Of("sync.network");

        var activated = await resets.ActivateAsync(reset);

        Assert.False(activated);
        Assert.Equal("sync.network", resets.Failure?.Code);
    }

    // A replace that failed on the network and was then cancelled still applied later, with nothing said.
    [Fact]
    public async Task AReplaceWhosePushWentUnansweredKeepsTheNewKeyOnScreen()
    {
        _keys.Replace = FinishOutcome.Queued;
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.Replace, Flows) { CurrentKey = "OLD-KEY" };
        await flow.AdvanceAsync();
        await flow.AdvanceAsync();
        flow.SetTyped(0, "CCCC");
        flow.SetTyped(1, "KKKK");

        await flow.AdvanceAsync();

        Assert.Equal(RecoveryKeyStep.Queued, flow.Step);
        Assert.Equal(14, flow.Groups.Count);
        Assert.Equal(["", ""], flow.Typed);
        Assert.True(flow.CanCancel);
        await flow.DiscardAsync();
        Assert.Contains("discard DRAFT", _keys.Calls);
    }

    [Fact]
    public async Task ASetUpWhosePushWentUnansweredKeepsTheKeyOnScreen()
    {
        _keys.Genesis = GenesisOutcome.Queued;
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.SetUp, Flows);
        await flow.StartAsync();
        await flow.AdvanceAsync();
        flow.SetTyped(0, "CCCC");
        flow.SetTyped(1, "KKKK");

        await flow.AdvanceAsync();

        Assert.Equal(RecoveryKeyStep.Queued, flow.Step);
        Assert.Equal(14, flow.Groups.Count);
    }

    [Fact]
    public async Task CancelWaitsWhileTheReplacesPushIsOut()
    {
        var hold = new TaskCompletionSource();
        _keys.ReplaceHold = hold;
        var flow = new RecoveryKeyFlow(RecoveryKeyPurpose.Replace, Flows) { CurrentKey = "OLD-KEY" };
        await flow.AdvanceAsync();
        await flow.AdvanceAsync();
        flow.SetTyped(0, "CCCC");
        flow.SetTyped(1, "KKKK");
        var before = flow.CanCancel;

        var finishing = flow.AdvanceAsync();
        var during = flow.CanCancel;
        hold.SetResult();
        await finishing;

        Assert.True(before);
        Assert.False(during);
        Assert.True(flow.CanCancel);
        Assert.Equal(RecoveryKeyStep.Done, flow.Step);
    }

    // Words that differ after the approver's approval applied took nothing back.
    [Fact]
    public async Task WordsThatDifferAfterTheOtherDeviceApprovedSayTheApprovalWasTakenBack()
    {
        _keys.Sessions.Enqueue(Session(new ApprovalPhase.Compare(["a", "b", "c", "d", "e"])));
        _keys.Sessions.Enqueue(Session(new ApprovalPhase.Withdrawn(ApprovalEnd.Mismatch)));
        using var flow = new ApprovalFlow(Flows, new ManualClock().DelayAsync, "REQ-OPEN");

        await flow.StartAsync();
        await flow.WordsDifferAsync();

        Assert.Equal(ApprovalStep.Withdrawn, flow.Step);
        Assert.Equal(ApprovalEnd.Mismatch, flow.EndReason);
        Assert.True(flow.HasEnded);
    }

    [Fact]
    public async Task ACancelThatLandedAfterTheApprovalAppliedIsTakenBack()
    {
        _keys.Sessions.Enqueue(Session(ApprovalPhase.Confirmed.Instance));
        _keys.Sessions.Enqueue(Session(new ApprovalPhase.Withdrawn(ApprovalEnd.User)));
        using var flow = new ApprovalFlow(Flows, new ManualClock().DelayAsync, "REQ-OPEN");
        await flow.StartAsync();

        await flow.CloseAsync();

        Assert.True(flow.TakenBack);
        Assert.Equal(["session REQ-OPEN", "cancel REQ-OPEN", "session REQ-OPEN"], _keys.Calls);
    }

    // The refusal's reason showed for one poll, then a plain cancel took its place.
    [Fact]
    public async Task AnApprovalThisComputerRefusedEndsOnItsReason()
    {
        _keys.Sessions.Enqueue(Session(ApprovalPhase.Confirmed.Instance));
        _keys.Sessions.Enqueue(Session(new ApprovalPhase.Refused("keys.stale")));
        var polled = new ManualClock();
        using var flow = new ApprovalFlow(Flows, polled.DelayAsync, "REQ-OPEN");
        await flow.StartAsync();

        await polled.TickAsync();

        Assert.Equal(ApprovalStep.Refused, flow.Step);
        Assert.Equal("keys.stale", flow.RefusedCode);
    }

    private static ApprovalSession Session(ApprovalPhase phase) =>
        new("REQ-NEW", ApprovalRole.NewDevice, phase, DateTimeOffset.UnixEpoch.AddMinutes(10));

    // Each wait ends when the test says, inside TickAsync, so a poll runs exactly when it should. A wait the flow
    // stopped polling on is left to the collector.
    private sealed class ManualClock
    {
        private TaskCompletionSource _tick = new();

        public Task DelayAsync(TimeSpan span, CancellationToken cancellationToken) => _tick.Task;

        public Task TickAsync()
        {
            var tick = _tick;
            _tick = new TaskCompletionSource();
            tick.SetResult();
            return Task.CompletedTask;
        }
    }
}
