using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamKeysTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly KeysTeam Admin = new(Team, "Data", TeamRole.Admin);

    private static readonly KeysTeam Owner = new(Team, "Data", TeamRole.Owner);

    private readonly FakeTeamCalls _calls = new();

    private static MemberKeys Member(string account, MemberKeyStatus status, bool self = false) =>
        new(account, account, null, self, TeamRole.Member, status, status == MemberKeyStatus.Holder);

    private static TeamKeys Keys(
        long? version = 3,
        bool holder = true,
        TeamKeyState state = TeamKeyState.Ok,
        StopCause? cause = null,
        params MemberKeys[] members) =>
        new(Team, "Data", version, state, cause, false, holder, members, []);

    private TeamKeysModel Model(KeysTeam team) =>
        new(team, () => Task.FromResult<ITeamCalls>(_calls), new StepUpRetry(_ => Task.CompletedTask));

    [Fact]
    public void TheStatusSaysAnEndedOrStoppedKeyBeforeAnythingElse()
    {
        Assert.Equal(TeamKeyStatus.Ended, TeamKeysModel.StatusOf(Keys(state: TeamKeyState.Ended), Admin));
        Assert.Equal(
            TeamKeyStatus.RestartHeld,
            TeamKeysModel.StatusOf(Keys(state: TeamKeyState.Stopped, cause: StopCause.RestartHeld), Admin));
        Assert.Equal(TeamKeyStatus.StoppedCatchUp, TeamKeysModel.StatusOf(Keys(state: TeamKeyState.Stopped), Admin));
        Assert.Equal(TeamKeyStatus.NoKeys, TeamKeysModel.StatusOf(Keys(version: null), Owner));
        Assert.Equal(TeamKeyStatus.NoHolderLeft, TeamKeysModel.StatusOf(Keys(holder: false), Owner));
        Assert.Equal(
            TeamKeyStatus.AwaitingConfirmation,
            TeamKeysModel.StatusOf(Keys(holder: false, members: [Member("A", MemberKeyStatus.Holder)]), Admin));
        Assert.Equal(TeamKeyStatus.Holder, TeamKeysModel.StatusOf(Keys(), Admin));
    }

    [Fact]
    public async Task AKeyOnlyANewerTableProReadsAsksForTheUpdateAndOffersNoAction()
    {
        var waiting = Member("A", MemberKeyStatus.AwaitingConfirmation);
        var newer = Member("B", MemberKeyStatus.UpdateNeeded);
        var model = Model(Admin);
        _calls.Keys = Keys(members: [waiting, newer]);
        await model.LoadAsync();
        Assert.Equal(TeamMemberAction.Confirm, model.ActionFor(waiting));
        Assert.Null(model.ActionFor(newer));

        _calls.Keys = _calls.Keys with { NeedsUpdate = true };
        await model.LoadAsync();

        Assert.Equal(TeamKeyStatus.UpdateNeeded, model.Status);
        Assert.Null(model.ActionFor(waiting));
        Assert.Equal(
            TeamKeyStatus.UpdateNeeded,
            TeamKeysModel.StatusOf(Keys(version: null, holder: false) with { RosterKnown = false, NeedsUpdate = true }, Owner));
    }

    [Theory]
    [InlineData(TeamKeyState.Ended, null, TeamKeyStatus.Ended)]
    [InlineData(TeamKeyState.Stopped, StopCause.RestartHeld, TeamKeyStatus.RestartHeld)]
    [InlineData(TeamKeyState.Stopped, StopCause.RestoreWait, TeamKeyStatus.RestoreWait)]
    [InlineData(TeamKeyState.Stopped, StopCause.CatchUp, TeamKeyStatus.StoppedCatchUp)]
    public void AKeyThatStoppedOrEndedShowsBeforeTheUpdateANewerOneWaitsFor(
        TeamKeyState state,
        StopCause? cause,
        TeamKeyStatus status) => Assert.Equal(
        status,
        TeamKeysModel.StatusOf(Keys() with { State = state, StoppedCause = cause, NeedsUpdate = true }, Owner));

    [Fact]
    public async Task CheckAgainRunsAPassForATeamThisComputerHasReadAndSaysWhenItFails()
    {
        _calls.Keys = Keys() with { NeedsUpdate = true };
        var admin = Model(Admin);
        await admin.RefreshAsync();
        Assert.Equal(TeamKeyStatus.UpdateNeeded, admin.Status);
        Assert.DoesNotContain("keys now", _calls.Calls);

        _calls.Fails["keys"] = SyncErrors.Of("sync.network");
        await admin.CheckAgainAsync();
        Assert.Equal(TeamKeyStatus.UpdateNeeded, admin.Status);
        Assert.Equal("sync.network", admin.LoadFailure?.Code);

        Assert.False(admin.CheckedJustNow);

        _calls.Fails.Remove("keys");
        await admin.CheckAgainAsync();
        Assert.Equal(TeamKeyStatus.UpdateNeeded, admin.Status);
        Assert.True(admin.CheckedJustNow);

        _calls.KeysAfterPass = Keys();
        await admin.CheckAgainAsync();
        Assert.Equal(TeamKeyStatus.Holder, admin.Status);
        Assert.Null(admin.LoadFailure);
        Assert.False(admin.CheckedJustNow);
    }

    // Comparing settles this computer's own pin; whoever it is about gets no key from it.
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ANewerKeyThatWaitsForSomeonesWordsConfirmsNobody(bool wordsDiffer)
    {
        var ben = Member("B", wordsDiffer ? MemberKeyStatus.WordsDiffer : MemberKeyStatus.Alert);
        var waits = new NextVersionWait(new VaultPerson("B", "Ben", null, false), wordsDiffer);
        var admin = Model(Admin);
        _calls.Keys = Keys(members: [ben, Member("C", MemberKeyStatus.AwaitingConfirmation)]) with
        {
            NextVersionWaitsFor = waits,
            RotationDue = true,
        };
        await admin.LoadAsync();

        Assert.Equal(TeamKeyStatus.NewestWaits, admin.Status);
        Assert.Equal((true, false), (admin.MustCompare("B"), admin.MustCompare("C")));
        Assert.False(admin.CanWrapCurrentVersion);
        Assert.Null(admin.ActionFor(admin.Member("C")!));
        Assert.True(await admin.AcceptKeyChangeAsync(ben, "IK", compared: true));
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("confirm", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public async Task AStoppedDeviceIsConfirmedAgainOnlyOnceTheNewestKeyIsInUse()
    {
        var device = new StoppedDevice("B", "Ben", null, false, "D", 2, CanReconfirm: true, ConfirmedAgain: false);
        var admin = Model(Admin);
        Assert.False(admin.CanConfirmAgain(device));

        var waits = new NextVersionWait(new VaultPerson("C", "Cleo", null, false), false);
        _calls.Keys = Keys() with { NextVersionWaitsFor = waits };
        await admin.LoadAsync();
        Assert.False(admin.CanConfirmAgain(device));

        _calls.Keys = Keys() with { NeedsUpdate = true };
        await admin.LoadAsync();
        Assert.False(admin.CanConfirmAgain(device));

        _calls.Keys = Keys();
        await admin.LoadAsync();
        Assert.True(admin.CanConfirmAgain(device));
        Assert.False(admin.CanConfirmAgain(device with { CanReconfirm = false }));
    }

    [Fact]
    public void ANewerKeyThatWaitsComesBeforeAnOfferToMakeOne()
    {
        var waits = new NextVersionWait(new VaultPerson("B", "Ben", null, false), false);

        Assert.Equal(
            TeamKeyStatus.NewestWaits,
            TeamKeysModel.StatusOf(Keys(version: null) with { NextVersionWaitsFor = waits }, Owner));
        Assert.Equal(
            TeamKeyStatus.StoppedCatchUp,
            TeamKeysModel.StatusOf(Keys(state: TeamKeyState.Stopped) with { NextVersionWaitsFor = waits }, Owner));
    }

    [Fact]
    public async Task ADueRotationNamesTheHoldersItWaitsForAndGoesOnWithoutThem()
    {
        var newer = Member("B", MemberKeyStatus.UpdateNeeded) with { Holder = true };
        var unconfirmed = Member("C", MemberKeyStatus.UpdateNeeded);
        var model = Model(Admin);
        _calls.Keys = Keys(members: [newer, unconfirmed, Member("A", MemberKeyStatus.Holder)]);
        await model.LoadAsync();
        Assert.Empty(model.RotationWaitsFor);

        _calls.Keys = _calls.Keys with { RotationDue = true };
        await model.LoadAsync();

        Assert.Equal(TeamKeyStatus.RotationDue, model.Status);
        Assert.Equal([newer], model.RotationWaitsFor);
        Assert.True(await model.RotateAsync(["B"]));
        Assert.Contains($"rotate {Team} B", _calls.Calls);
    }

    // After a recovery the computer can't prove who should get the next key. A newcomer who never had it holds nothing up.
    [Fact]
    public async Task ADueRotationNamesWhomToConfirmAgain()
    {
        var again = Member("B", MemberKeyStatus.AwaitingConfirmation) with { Holder = true };
        var newcomer = Member("C", MemberKeyStatus.AwaitingConfirmation);
        var newer = Member("D", MemberKeyStatus.UpdateNeeded) with { Holder = true };
        var model = Model(Admin);
        _calls.Keys = Keys(members: [again, newcomer, newer, Member("A", MemberKeyStatus.Holder)]) with { RotationDue = true };
        await model.LoadAsync();

        Assert.Equal([again, newer], model.RotationWaitsFor);
        Assert.Equal([again], model.RotationWaitsForConfirming);
    }

    // The holder left may be one whose newest keys this version can't read, and a restart would take the key from them.
    [Fact]
    public void AHolderWhoseKeysNeedAnUpdateIsStillAHolder()
    {
        var newer = Member("B", MemberKeyStatus.UpdateNeeded);

        Assert.Equal(
            TeamKeyStatus.AwaitingConfirmation,
            TeamKeysModel.StatusOf(Keys(holder: false, members: [newer with { Holder = true }]), Owner));
        Assert.Equal(TeamKeyStatus.NoHolderLeft, TeamKeysModel.StatusOf(Keys(holder: false, members: [newer]), Owner));
    }

    // Every member sees what someone who left could read, as the macOS app lists Credentials to Rotate.
    [Fact]
    public async Task TheCredentialsALeaverCouldReadAreListedForEveryMemberAndAFailedReadKeepsTheLast()
    {
        _calls.Keys = Keys();
        _calls.ToRotate = [new CredentialToRotate("env_1", "library_connection", "C-1", null, null, "password")];
        var member = Model(new KeysTeam(Team, "Data", TeamRole.Member));

        await member.LoadAsync();
        _calls.Fails["credentials"] = SyncErrors.Of("sync.network");
        await member.LoadAsync();

        Assert.Equal("password", Assert.Single(member.ToRotate).Field);
        Assert.Equal(2, _calls.Calls.Count(call => call == "credentials " + Team));
    }

    // E2E W12: the approval brought the team's version before this computer read who holds it. No one on the roster reads
    // as holding it yet, and Start over then would replace a key the account holds, so an owner is offered none.
    [Fact]
    public void AnOwnerWhoseComputerHasNotReadWhoHoldsTheKeyIsOfferedNoRestart()
    {
        var unread = Keys(holder: false, members: [Member("A", MemberKeyStatus.AwaitingConfirmation, self: true)])
            with { HoldersKnown = false };

        Assert.Equal(TeamKeyStatus.ReadingKeys, TeamKeysModel.StatusOf(unread, Owner));
        Assert.Equal(TeamKeyStatus.NoHolderLeft, TeamKeysModel.StatusOf(unread with { HoldersKnown = true }, Owner));
    }

    // E2E O5: the web portal made the team after this computer's last pass, so no version yet says nothing about its keys.
    [Fact]
    public void AnOwnerWhoseComputerHasNotReadTheTeamIsOfferedNoCreate()
    {
        var unread = Keys(version: null, holder: false) with { RosterKnown = false };

        Assert.Equal(TeamKeyStatus.ReadingKeys, TeamKeysModel.StatusOf(unread, Owner));
        Assert.Equal(TeamKeyStatus.NoKeys, TeamKeysModel.StatusOf(unread with { RosterKnown = true }, Owner));
    }

    [Fact]
    public async Task ShowingATeamThisComputerHasNotReadRunsOnePassThenOffersCreate()
    {
        _calls.Keys = Keys(version: null, holder: false) with { RosterKnown = false };
        _calls.KeysAfterPass = Keys(version: null, holder: false);
        var owner = Model(Owner);

        await owner.RefreshAsync();

        Assert.Equal(1, _calls.Calls.Count(call => call == "keys now"));
        Assert.Equal(TeamKeyStatus.NoKeys, owner.Status);
        Assert.Null(owner.LoadFailure);
    }

    [Fact]
    public async Task TeamsAPageShowsUnreadShareOnePass()
    {
        _calls.Keys = Keys(version: null, holder: false) with { RosterKnown = false };
        _calls.KeysAfterPass = Keys(version: null, holder: false);
        var gate = new TaskCompletionSource();
        _calls.KeysPassGate = gate;
        var pass = new SharedKeysPass(() => Task.FromResult<ITeamCalls>(_calls));
        var first = new TeamKeysModel(Owner, () => Task.FromResult<ITeamCalls>(_calls), new StepUpRetry(_ => Task.CompletedTask), pass);
        var second = new TeamKeysModel(Admin, () => Task.FromResult<ITeamCalls>(_calls), new StepUpRetry(_ => Task.CompletedTask), pass);

        var refreshes = Task.WhenAll(first.RefreshAsync(), second.RefreshAsync());
        gate.SetResult();
        await refreshes;

        Assert.Equal(1, _calls.Calls.Count(call => call == "keys now"));
        Assert.Equal(TeamKeyStatus.NoKeys, first.Status);
        Assert.Equal(TeamKeyStatus.NoKeys, second.Status);
    }

    [Fact]
    public async Task ShowingATeamThisComputerHasReadRunsNoPass()
    {
        _calls.Keys = Keys();
        var admin = Model(Admin);

        await admin.RefreshAsync();

        Assert.DoesNotContain("keys now", _calls.Calls);
        Assert.Equal(TeamKeyStatus.Holder, admin.Status);
    }

    [Fact]
    public async Task APassThatFailsWhileTheTeamIsUnreadSaysWhyAndOffersNoKeyAction()
    {
        _calls.Keys = Keys(version: null, holder: false) with { RosterKnown = false };
        _calls.Fails["keys"] = SyncErrors.Of("sync.network");
        var owner = Model(Owner);

        await owner.RefreshAsync();

        Assert.Equal(TeamKeyStatus.ReadingKeys, owner.Status);
        Assert.Equal("sync.network", owner.LoadFailure?.Code);
    }

    [Fact]
    public void AComputerWaitingWhileItIsTheOnlyOwnerOrAdminIsToldToMakeAnAdmin()
    {
        var waiting = Keys(holder: false, members: [Member("A", MemberKeyStatus.Holder)]) with { SoleConfirmer = true };
        var holding = Keys() with { SoleConfirmer = true };

        Assert.Equal(TeamKeyStatus.AwaitingAnotherAdmin, TeamKeysModel.StatusOf(waiting, Owner));
        Assert.Equal(TeamKeyStatus.Holder, TeamKeysModel.StatusOf(holding, Owner));
    }

    [Fact]
    public async Task OnlyAHolderWhoManagesKeysConfirmsAndAKeyChangeIsComparedFirst()
    {
        _calls.Keys = Keys(members: [Member("A", MemberKeyStatus.AwaitingConfirmation), Member("B", MemberKeyStatus.Alert),
            Member("ME", MemberKeyStatus.Holder, self: true)]);
        var admin = Model(Admin);
        var member = Model(new KeysTeam(Team, "Data", TeamRole.Member));

        await admin.LoadAsync();
        await member.LoadAsync();

        Assert.Equal(TeamMemberAction.Confirm, admin.ActionFor(admin.Member("A")!));
        Assert.Equal(TeamMemberAction.CompareKeyChange, admin.ActionFor(admin.Member("B")!));
        Assert.Null(admin.ActionFor(admin.Member("ME")!));
        Assert.Null(member.ActionFor(member.Member("A")!));
        Assert.Equal(["A"], admin.RestartCandidates.Select(each => each.Account));
        Assert.Equal(["B"], admin.RestartWaitsForKeyChange.Select(each => each.Account));
    }

    [Fact]
    public async Task AcceptingAKeyChangePinsItAndAnAdminWrapsTheKeyToIt()
    {
        _calls.Keys = Keys(members: [Member("B", MemberKeyStatus.Alert)]);
        var admin = Model(Admin);
        await admin.LoadAsync();

        var accepted = await admin.AcceptKeyChangeAsync(admin.Member("B")!, "IK", compared: true);

        Assert.True(accepted);
        Assert.Equal(
            [
                $"team keys {Team}", "notices", $"credentials {Team}", "accept change B IK True as B",
                $"confirm {Team} B as B",
                $"team keys {Team}", "notices", $"credentials {Team}",
            ],
            _calls.Calls);
    }

    [Fact]
    public async Task APersonWhoseWordsDifferedIsComparedAgainAndLeftOutOfARestart()
    {
        _calls.Keys = Keys(members: [Member("A", MemberKeyStatus.WordsDiffer), Member("ME", MemberKeyStatus.Holder, self: true)]);
        var admin = Model(Admin);
        var member = Model(new KeysTeam(Team, "Data", TeamRole.Member));

        await admin.LoadAsync();
        await member.LoadAsync();

        Assert.Equal(TeamMemberAction.CompareAgain, admin.ActionFor(admin.Member("A")!));
        Assert.Equal(TeamMemberAction.CompareAgain, member.ActionFor(member.Member("A")!));
        Assert.Empty(admin.RestartCandidates);
        Assert.Empty(admin.RestartWaitsForKeyChange);
        Assert.Equal(["A"], admin.RestartWaitsForWords.Select(each => each.Account));
    }

    [Fact]
    public async Task ConfirmingSettlesTheWordsShownFirstAndOnlyAKeyHolderWhoManagesKeysSharesTheKey()
    {
        _calls.Keys = Keys(members: [Member("A", MemberKeyStatus.WordsDiffer)]);
        var shown = new KeyFingerprint("their-ik", ["f"], "qr");
        var admin = Model(Admin);
        var member = Model(new KeysTeam(Team, "Data", TeamRole.Member));
        await admin.LoadAsync();
        await member.LoadAsync();

        Assert.True(await admin.ConfirmAsync(admin.Member("A")!, shown));
        Assert.True(await member.ConfirmAsync(member.Member("A")!, shown));
        Assert.True(await admin.WordsDifferAsync("A", shown));

        Assert.Equal(
            ["words match A their-ik as A", $"confirm {Team} A as A", "words match A their-ik as A", "words differ A their-ik"],
            _calls.Calls.Where(call => call.StartsWith("words", StringComparison.Ordinal)
                || call.StartsWith("confirm", StringComparison.Ordinal)));
    }

    [Fact]
    public async Task AFailedActionSaysWhyAndReadsTheKeysAgain()
    {
        _calls.Keys = Keys();
        _calls.Fails["rotate"] = SyncErrors.Of("sync.rejected");
        var owner = Model(Owner);

        var rotated = await owner.RotateAsync([]);

        Assert.False(rotated);
        Assert.Equal("sync.rejected", owner.Failure?.Code);
        Assert.NotNull(owner.Snapshot);
        Assert.Null(owner.Work);
    }

    [Fact]
    public void TheNoticesAreThisTeamsAndItsMembersOnly()
    {
        var keys = Keys(members: [Member("A", MemberKeyStatus.Alert)]);
        KeyNotice[] notices =
        [
            new("N-1", new KeyNoticeKind.KeysChanged("A")),
            new("N-2", new KeyNoticeKind.KeysChanged("STRANGER")),
            new("N-3", new KeyNoticeKind.RestartHeld(Team, "A")),
            new("N-4", new KeyNoticeKind.TeamKeyRestarted("team_other")),
            new("N-5", new KeyNoticeKind.DeviceRemoved("D")),
        ];

        var mine = TeamKeysModel.NoticesFor(notices, Team, keys);

        Assert.Equal(["N-1", "N-3"], mine.Select(notice => notice.Id));
        Assert.Equal(TeamKeyNoticeKind.RestartHeld, mine[1].Kind);
        Assert.True(Admin.ManagesKeys);
        Assert.False(new KeysTeam(Team, "Data", TeamRole.Editor).ManagesKeys);
        Assert.False(new KeysTeam(Team, "Data", null).ManagesKeys);
    }
}
