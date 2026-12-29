using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SyncPaneTests
{
    private static readonly DateTimeOffset Noon = new(2026, 11, 27, 12, 0, 0, TimeSpan.Zero);

    private static readonly SyncStatus Idle = new(SyncPhase.Idle, null, Noon, null, 0, 0, 0, 0) { LastSynced = Noon };

    private static readonly KeyState Approved = new KeyState.Approved(1, "D");

    [Fact]
    public void AnUnlicensedPcThatIsOffShowsNoSwitchesAndNoGate()
    {
        var pane = Pane(SyncProvider.Off, FeatureAccess.SignedOut);

        Assert.True(pane.OffersTableProSync);
        Assert.False(pane.ShowsGate);
        Assert.False(pane.ShowsCategories);
        Assert.Null(pane.Status);
    }

    [Fact]
    public void TheSwitchesShowBeforeTheFirstUpload()
    {
        var pane = Pane(SyncProvider.Off, FeatureAccess.Available);

        Assert.True(pane.ShowsCategories);
        Assert.False(pane.OffersSyncNow);
    }

    [Fact]
    public void AnUpToDatePcShowsWhenItLastSyncedAndSyncNow()
    {
        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved);

        Assert.Equal(SyncStatusKind.UpToDate, pane.Status);
        Assert.Equal(Noon, pane.LastSynced);
        Assert.True(pane.OffersSyncNow);
        Assert.False(pane.ShowsGate);
        Assert.Null(pane.Notice);
    }

    [Fact]
    public void ChangesWaitingForApprovalSayHowManyAndStayApartFromThisPcsOwnApproval()
    {
        var waiting = Idle with { Phase = SyncPhase.NeedsApproval, WaitingApprovals = 3 };

        var changes = Pane(SyncProvider.TableProSync, FeatureAccess.Available, waiting, Approved);
        var device = Pane(SyncProvider.TableProSync, FeatureAccess.Available, waiting, new KeyState.NeedsApproval(null));

        Assert.Equal(SyncStatusKind.ChangesNeedApproval, changes.Status);
        Assert.Equal(3, changes.ChangesAwaitingApproval);
        Assert.Null(changes.Problem);
        Assert.Equal(SyncStatusKind.NeedsApproval, device.Status);
        Assert.Equal(0, device.ChangesAwaitingApproval);
    }

    [Fact]
    public void ReviewShowsBesideTheStatusWhateverItSays()
    {
        var syncing = Idle with { Phase = SyncPhase.Syncing, WaitingApprovals = 2 };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, syncing, Approved);

        Assert.Equal(SyncStatusKind.Syncing, pane.Status);
        Assert.Equal(2, pane.WaitingApprovals);
        Assert.True(pane.OffersReview);
        Assert.False(pane.ShowsWaitingCard);
    }

    [Fact]
    public void TeamValuesWaitingWhileSyncIsOffGetACardOfTheirOwn()
    {
        var waiting = SyncStatus.Off with { Phase = SyncPhase.NeedsApproval, WaitingApprovals = 1 };

        var pane = Pane(SyncProvider.Off, FeatureAccess.SignedOut, waiting);
        var nothing = Pane(SyncProvider.Off, FeatureAccess.SignedOut, SyncStatus.Off);

        Assert.Null(pane.Status);
        Assert.True(pane.ShowsWaitingCard);
        Assert.True(pane.OffersReview);
        Assert.False(nothing.ShowsWaitingCard);
        Assert.False(nothing.OffersReview);
    }

    [Fact]
    public void TeamLibraryConflictsTakeUpToDatesPlaceWithResolveAfterTheApprovals()
    {
        var conflicts = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved) with
        {
            WaitingConflicts = 1,
        });
        var both = SyncPane.For(Inputs(
            SyncProvider.TableProSync,
            FeatureAccess.Available,
            Idle with { WaitingApprovals = 2 },
            Approved) with { WaitingConflicts = 3 });

        Assert.Equal(SyncStatusKind.UpToDate, conflicts.Status);
        Assert.True(conflicts.WaitsInStatus);
        Assert.Equal([SyncWaiting.Conflicts], conflicts.Waits);
        Assert.Empty(conflicts.WaitsUnderTitle);
        Assert.True(conflicts.OffersResolve);
        Assert.False(conflicts.OffersReview);
        Assert.Equal([SyncWaiting.Approvals, SyncWaiting.Conflicts], both.Waits);
        Assert.Equal([SyncWaiting.Conflicts], both.WaitsUnderTitle);
        Assert.True(both.OffersReview);
        Assert.True(both.OffersResolve);
    }

    [Fact]
    public void ConflictsStayInSightUnderAPassOrTheApprovalStatus()
    {
        var syncing = SyncPane.For(Inputs(
            SyncProvider.TableProSync,
            FeatureAccess.Available,
            Idle with { Phase = SyncPhase.Syncing, WaitingApprovals = 1 },
            Approved) with { WaitingConflicts = 1 });
        var approval = SyncPane.For(Inputs(
            SyncProvider.TableProSync,
            FeatureAccess.Available,
            Idle with { Phase = SyncPhase.NeedsApproval, WaitingApprovals = 1 },
            Approved) with { WaitingConflicts = 2 });

        Assert.False(syncing.WaitsInStatus);
        Assert.Equal([SyncWaiting.Approvals, SyncWaiting.Conflicts], syncing.WaitsUnderTitle);
        Assert.Equal(SyncStatusKind.ChangesNeedApproval, approval.Status);
        Assert.Equal([SyncWaiting.Conflicts], approval.WaitsUnderTitle);
        Assert.Equal(2, approval.WaitingConflicts);
    }

    [Fact]
    public void ConflictsWhileSyncIsOffGetTheWaitingCardWithResolve()
    {
        var conflicts = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available, SyncStatus.Off) with
        {
            WaitingConflicts = 1,
        });
        var both = SyncPane.For(Inputs(
            SyncProvider.Off,
            FeatureAccess.Available,
            SyncStatus.Off with { Phase = SyncPhase.NeedsApproval, WaitingApprovals = 1 }) with { WaitingConflicts = 1 });
        var none = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available, SyncStatus.Off) with
        {
            WaitingConflicts = -1,
        });

        Assert.True(conflicts.ShowsWaitingCard);
        Assert.True(conflicts.OffersResolve);
        Assert.False(conflicts.OffersReview);
        Assert.Empty(conflicts.WaitsUnderTitle);
        Assert.Equal([SyncWaiting.Conflicts], both.WaitsUnderTitle);
        Assert.False(none.ShowsWaitingCard);
        Assert.False(none.OffersResolve);
    }

    [Theory]
    [InlineData(SyncPhase.Syncing, SyncStatusKind.Syncing, false)]
    [InlineData(SyncPhase.Waiting, SyncStatusKind.Waiting, true)]
    [InlineData(SyncPhase.PullOnly, SyncStatusKind.DownloadingOnly, true)]
    [InlineData(SyncPhase.Unavailable, SyncStatusKind.Unavailable, true)]
    public void EachPhaseHasItsStatus(SyncPhase phase, SyncStatusKind expected, bool offersSyncNow)
    {
        var status = Idle with { Phase = phase, Problem = phase == SyncPhase.Unavailable ? "sync.network" : null };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, status, Approved);

        Assert.Equal(expected, pane.Status);
        Assert.Equal(offersSyncNow, pane.OffersSyncNow);
        Assert.Equal(phase == SyncPhase.Unavailable ? "sync.network" : null, pane.Problem);
    }

    [Fact]
    public void APcWaitingForApprovalSaysSoUnlessAPassRuns()
    {
        var waiting = new KeyState.NeedsApproval("R");

        Assert.Equal(
            SyncStatusKind.NeedsApproval,
            Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, waiting).Status);
        Assert.Equal(
            SyncStatusKind.Syncing,
            Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle with { Phase = SyncPhase.Syncing }, waiting)
                .Status);
        Assert.Equal(
            SyncStatusKind.NeedsRecoveryKey,
            Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, KeyState.NoKeys.Instance).Status);
    }

    // A launch shows the last sync the core kept, and a pass that failed never moves it.
    [Fact]
    public void TheLastSyncIsTheOneThatGotThroughNotTheLastPass()
    {
        var failedLater = Idle with { LastPass = Noon.AddHours(1), LastSynced = Noon };
        var never = Idle with { LastSynced = null };

        Assert.Equal(Noon, Pane(SyncProvider.TableProSync, FeatureAccess.Available, failedLater, Approved).LastSynced);
        Assert.Null(Pane(SyncProvider.TableProSync, FeatureAccess.Available, never, Approved).LastSynced);
    }

    // The core leaves a pass that failed for good at rest with its code, as on the Mac.
    [Theory]
    [InlineData(SyncPhase.Idle, "sync.server_too_old", SyncStatusKind.Unavailable)]
    [InlineData(SyncPhase.Idle, "sync.state.newer_format", SyncStatusKind.Unavailable)]
    [InlineData(SyncPhase.NeedsApproval, "sync.signed_out", SyncStatusKind.Unavailable)]
    [InlineData(SyncPhase.Idle, "sync.network", SyncStatusKind.Waiting)]
    [InlineData(SyncPhase.Idle, "account.unreachable", SyncStatusKind.Waiting)]
    [InlineData(SyncPhase.Idle, "sync.cancelled", SyncStatusKind.UpToDate)]
    [InlineData(SyncPhase.Idle, "sync.adapter.unreadable", SyncStatusKind.UpToDate)]
    public void APassThatFailedAtRestIsNeverUpToDate(SyncPhase phase, string code, SyncStatusKind expected)
    {
        var status = Idle with { Phase = phase, Problem = code };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, status, Approved);

        Assert.Equal(expected, pane.Status);
        Assert.Equal(expected == SyncStatusKind.UpToDate ? null : code, pane.Problem);
    }

    // E2E 0114 O1: copies the pull refused stayed out while the status read up to date.
    [Fact]
    public void WhatStaysOutOfSyncTakesThePlaceOfUpToDateAndWaitingValuesStayFirst()
    {
        var unsynced = new SyncUnsynced(2, 1, 0, 0, 0, 1, 0);
        var resting = Idle with { Unsynced = unsynced };
        var waiting = resting with { WaitingApprovals = 1 };
        var syncing = resting with { Phase = SyncPhase.Syncing };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, resting, Approved);
        var withApprovals = Pane(SyncProvider.TableProSync, FeatureAccess.Available, waiting, Approved);
        var running = Pane(SyncProvider.TableProSync, FeatureAccess.Available, syncing, Approved);

        Assert.Equal(SyncStatusKind.NotSynced, pane.Status);
        Assert.Equal(unsynced, pane.Unsynced);
        Assert.True(pane.OffersSyncNow);
        Assert.False(pane.WaitsInStatus);
        Assert.Equal(SyncStatusKind.NotSynced, withApprovals.Status);
        Assert.True(withApprovals.WaitsInStatus);
        Assert.Equal(unsynced, withApprovals.Unsynced);
        Assert.Equal(SyncStatusKind.Syncing, running.Status);
        Assert.Equal(SyncUnsynced.None, running.Unsynced);
    }

    // E2E 0114 O2: a PC left out of a key change offers to be approved again where the status says so.
    [Theory]
    [InlineData(SyncLockCause.LeftOutOfRotation, true, true)]
    [InlineData(SyncLockCause.Unanchored, true, true)]
    [InlineData(SyncLockCause.PersonalStopped, true, true)]
    [InlineData(SyncLockCause.OwnAccountReset, true, false)]
    [InlineData(SyncLockCause.DeviceRemoved, false, false)]
    [InlineData(SyncLockCause.AccountEnded, false, false)]
    [InlineData(SyncLockCause.UpdateNeeded, false, false)]
    public void ALockedPcOffersTheWaysBackItsLockLeaves(SyncLockCause cause, bool approval, bool recovery)
    {
        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, new KeyState.Locked(cause));

        Assert.Equal(SyncStatusKind.Locked, pane.Status);
        Assert.Equal(approval, pane.OffersApproval);
        Assert.Equal(recovery, pane.OffersRecovery);
        Assert.False(pane.OffersRecoveryKeySetup);
    }

    [Fact]
    public void APcWaitingForApprovalOrForAKeyOffersItsStep()
    {
        var waiting = Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, new KeyState.NeedsApproval("R"));
        var keyless = Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, KeyState.NoKeys.Instance);
        var approved = Pane(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved);

        Assert.True(waiting.OffersApproval);
        Assert.True(waiting.OffersRecovery);
        Assert.True(keyless.OffersRecoveryKeySetup);
        Assert.False(keyless.OffersApproval);
        Assert.False(approved.OffersApproval || approved.OffersRecovery || approved.OffersRecoveryKeySetup);
    }

    [Fact]
    public void ALockedPcNamesItsCause()
    {
        var pane = Pane(
            SyncProvider.TableProSync,
            FeatureAccess.Available,
            Idle,
            new KeyState.Locked(SyncLockCause.LeftOutOfRotation));

        Assert.Equal(SyncStatusKind.Locked, pane.Status);
        Assert.Equal(SyncLockCause.LeftOutOfRotation, pane.LockCause);
    }

    [Fact]
    public void AKeyStoreThatHasNotAnsweredIsAWaitNotAFailure()
    {
        var status = Idle with { Phase = SyncPhase.Unavailable, Problem = "sync.device_store.locked" };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, status, Approved);

        Assert.Equal(SyncStatusKind.Waiting, pane.Status);
    }

    [Fact]
    public void AServiceThatIsStillOpeningIsStartingAndOneThatFailedSaysWhy()
    {
        var opening = Pane(SyncProvider.TableProSync, FeatureAccess.Available);
        var failed = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Available) with
        {
            OpenFailure = SyncErrors.Of("sync.state.busy"),
        });

        Assert.Equal(SyncStatusKind.Starting, opening.Status);
        Assert.False(opening.OffersSyncNow);
        Assert.Equal(SyncStatusKind.Unavailable, failed.Status);
        Assert.Equal("sync.state.busy", failed.Problem);
    }

    [Fact]
    public void AnotherAccountAsksBeforeAnyStatus()
    {
        var status = Idle with { Phase = SyncPhase.NewIdentity };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Available, status, Approved);

        Assert.Equal(SyncNotice.NewIdentity, pane.Notice);
        Assert.Null(pane.Status);
        Assert.False(pane.OffersSyncNow);
    }

    [Fact]
    public void ALapsedPlanPausesUploadsAndKeepsDownloading()
    {
        var status = Idle with { Phase = SyncPhase.PullOnly };

        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.Expired, status, Approved);

        Assert.Equal(SyncNotice.UploadsPaused, pane.Notice);
        Assert.Equal(SyncStatusKind.DownloadingOnly, pane.Status);
        Assert.True(pane.ShowsGate);
        Assert.True(pane.ShowsCategories);
    }

    [Fact]
    public void APersonalScopeTheServerHoldsReadOnlyPausesUploads()
    {
        var pane = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved) with
        {
            Scopes = [new SyncScopeStatus("personal", false, null, null, null)],
        });

        Assert.Equal(SyncNotice.UploadsPaused, pane.Notice);
    }

    [Fact]
    public void ASignedOutPcOnTableProSyncShowsTheGateInPlaceOfTheStatus()
    {
        var pane = Pane(SyncProvider.TableProSync, FeatureAccess.SignedOut, Idle, Approved);

        Assert.True(pane.ShowsGate);
        Assert.Null(pane.Status);
        Assert.False(pane.ShowsCategories);
    }

    [Fact]
    public void TheServersSwitchesAreSaidAndPersonalSyncOffIsTheOneNotice()
    {
        var history = new SyncScopeStatus("history", true, null, null, false);
        var passwords = new SyncScopeStatus("personal", true, null, false, null);
        var personalOff = new SyncScopeStatus("personal", true, false, false, null);

        Assert.Equal(
            [SyncServerPolicy.PasswordsOff, SyncServerPolicy.HistoryOff],
            SyncPane.PoliciesOf([passwords, history]));
        Assert.Equal([SyncServerPolicy.PersonalSyncOff], SyncPane.PoliciesOf([personalOff, history]));
        var refused = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved) with
        {
            Scopes = [personalOff],
        });
        Assert.Null(refused.Status);
        Assert.True(refused.PasswordsOffOnServer);
        Assert.True(refused.OffersTableProSync);
        Assert.False(SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available) with { Scopes = [personalOff] })
            .OffersTableProSync);
    }

    [Fact]
    public void AServerThatHoldsPasswordsShowsTheSwitchOffAndTheStoredChoiceComesBackOnceItAllowsThem()
    {
        var sync = new SyncSettings { Provider = SyncProvider.TableProSync };
        var stored = sync with { };
        var inputs = Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved);

        SyncScopeStatus[] holds =
        [
            new("personal", true, null, false, null),
            new("personal", true, false, null, null),
        ];
        foreach (var hold in holds)
        {
            var held = SyncPane.For(inputs with { Scopes = [hold] });
            Assert.True(held.PasswordsOffOnServer);
            Assert.False(held.PasswordsSwitch(sync));
        }

        Assert.Equal(stored, sync);
        Assert.True(sync.Passwords);

        var allowed = SyncPane.For(inputs with { Scopes = [new SyncScopeStatus("personal", true, null, true, null)] });
        Assert.True(allowed.PasswordsSwitch(sync));
        Assert.False(allowed.PasswordsSwitch(sync with { Passwords = false }));
    }

    [Fact]
    public void AnotherAccountIsAskedAboutWhileOffToo()
    {
        var off = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available) with { AwaitsAccountChoice = true });
        var on = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved) with
        {
            AwaitsAccountChoice = true,
        });

        Assert.Equal(SyncNotice.NewIdentity, off.Notice);
        Assert.Equal(SyncNotice.NewIdentity, on.Notice);
        Assert.Null(on.Status);
    }

    [Fact]
    public void AProfileThatRequiresTableProSyncLocksThePickerAndWaitsForTheUploadsReview()
    {
        var forced = new PersonalSyncChoices([SyncProvider.TableProSync], SyncProvider.TableProSync, true);

        var waiting = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available) with { Choices = forced });
        var signedOut = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.SignedOut) with { Choices = forced });
        var asked = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available) with
        {
            Choices = forced,
            AwaitsAccountChoice = true,
        });
        var on = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved) with
        {
            Choices = forced,
        });

        Assert.Equal(SyncNotice.AwaitsUpload, waiting.Notice);
        Assert.True(waiting.ProviderLocked);
        Assert.True(waiting.OffersTableProSync);
        Assert.False(waiting.ShowsGate);
        Assert.Null(signedOut.Notice);
        Assert.True(signedOut.ShowsGate);
        Assert.Equal(SyncNotice.NewIdentity, asked.Notice);
        Assert.Null(on.Notice);
        Assert.True(on.ProviderLocked);
        Assert.Equal(SyncStatusKind.UpToDate, on.Status);
    }

    [Fact]
    public void AProfileThatLeavesOnlyOffOffersNoTableProSyncAndNoSwitches()
    {
        var none = new PersonalSyncChoices([SyncProvider.Off], SyncProvider.Off, true);
        var empty = new PersonalSyncChoices([], null, true);

        var off = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available) with { Choices = none });
        var nothing = SyncPane.For(Inputs(SyncProvider.Off, FeatureAccess.Available) with { Choices = empty });
        var free = Pane(SyncProvider.Off, FeatureAccess.Available);

        Assert.False(off.OffersTableProSync);
        Assert.True(off.ProviderLocked);
        Assert.False(off.ShowsCategories);
        Assert.Null(off.Notice);
        Assert.False(nothing.OffersTableProSync);
        Assert.True(nothing.ProviderLocked);
        Assert.False(free.ProviderLocked);
    }

    [Fact]
    public void ACompanyServerInItsGraceSaysUntilWhenAndOneThatLapsedPausesUploads()
    {
        var ends = Noon.AddDays(14);
        var grace = new ServerLicense("l1", "paid", 10, ["service_sync"], Noon, ends, ServerLicenseState.Grace);
        var inputs = Inputs(SyncProvider.TableProSync, FeatureAccess.Available, Idle, Approved);

        var inGrace = SyncPane.For(inputs with { ServerLicense = grace });
        var lapsed = SyncPane.For(Inputs(SyncProvider.TableProSync, FeatureAccess.Expired, Idle with
        {
            Phase = SyncPhase.PullOnly,
        }, Approved) with
        {
            ServerLicense = grace with { State = ServerLicenseState.Lapsed },
        });
        var ours = Pane(SyncProvider.TableProSync, FeatureAccess.Expired, Idle with { Phase = SyncPhase.PullOnly }, Approved);

        Assert.Equal(SyncNotice.Grace, inGrace.Notice);
        Assert.Equal(ends, inGrace.GraceEndsAt);
        Assert.Equal(SyncStatusKind.UpToDate, inGrace.Status);
        Assert.Equal(SyncNotice.UploadsPaused, lapsed.Notice);
        Assert.True(lapsed.SelfHosted);
        Assert.Null(lapsed.GraceEndsAt);
        Assert.Equal(SyncNotice.UploadsPaused, ours.Notice);
        Assert.False(ours.SelfHosted);
    }

    [Fact]
    public void ThePlanFeatureIsTheMacAppsCode()
    {
        Assert.Equal(PlanFeatures.ServiceSync, SyncPane.Feature);
    }

    private static SyncPane Pane(
        SyncProvider provider,
        FeatureAccess access,
        SyncStatus? status = null,
        KeyState? keys = null) =>
        SyncPane.For(Inputs(provider, access, status, keys));

    private static SyncPaneInputs Inputs(
        SyncProvider provider,
        FeatureAccess access,
        SyncStatus? status = null,
        KeyState? keys = null) =>
        new(provider, access, status, [], keys, null);
}
