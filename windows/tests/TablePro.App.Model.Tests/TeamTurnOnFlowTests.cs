using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamTurnOnFlowTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly TeamPersonAtRisk Ana = new(
        "ACCT-ANA",
        null,
        null,
        [TeamRiskReason.OldApp],
        [new TeamOldDevice("Studio", "macos", "0.88.0", null)]);

    private static readonly TeamPersonAtRisk Ben = new("ACCT-BEN", "Ben", null, [TeamRiskReason.NoKeys], []);

    private readonly FakeTeamCalls _calls = new() { Keys = Keys(version: 3) };
    private int _stepUps;

    private static TeamKeys Keys(long? version) => new(
        Team,
        "Data",
        version,
        TeamKeyState.Ok,
        null,
        false,
        version is not null,
        [new MemberKeys("acct-ana", "Ana", "ana@example.com", false, TeamRole.Editor, MemberKeyStatus.Holder)],
        []);

    private static TeamView View(TeamEncryptionState state = TeamEncryptionState.Off) => new(
        Team,
        "Data",
        TeamRole.Owner,
        true,
        [],
        [new TeamQuery(Team, "Q-1", "Big report", "SELECT 1", null, null, 0, null, null)],
        [],
        Encryption: new TeamEncryption(state));

    private static TeamEncryptionReadiness Ready(
        IReadOnlyList<TeamEncryptionBlocker>? blockers = null,
        IReadOnlyList<TeamPersonAtRisk>? people = null) =>
        new(TeamEncryptionState.Off, 42, blockers ?? [], people ?? [], false);

    private TeamTurnOnFlow Flow(TeamEncryptionState state = TeamEncryptionState.Off) => new(
        View(state),
        () => Task.FromResult<ITeamCalls>(_calls),
        new StepUpRetry(_ =>
        {
            _stepUps++;
            return Task.CompletedTask;
        }));

    [Fact]
    public async Task ACheckedTeamTurnsOnOnceTheOwnerStepsUp()
    {
        _calls.Readiness = Ready();
        _calls.NextConversion = new TeamConversion(TeamConversionPhase.Converting, 0, 42, []);
        _calls.Fails["turn-on"] = SyncErrors.Of("sync.step_up_required") with
        {
            StepUp = new StepUpChallenge(["urn:tablepro:step-up"], null),
        };
        var flow = Flow();
        Assert.False(flow.CanTurnOn);

        await flow.CheckAsync();
        Assert.True(flow.CanTurnOn);
        await flow.TurnOnAsync();

        Assert.Equal(1, _stepUps);
        Assert.Equal(TeamTurnOnStep.Started, flow.Step);
        Assert.False(flow.IsDone);
        Assert.Equal(2, _calls.Calls.Count(call => call.StartsWith("turn-on", StringComparison.Ordinal)));
    }

    [Fact]
    public async Task AnEmptyTeamIsDoneAtOnce()
    {
        var flow = Flow();
        await flow.CheckAsync();

        await flow.TurnOnAsync();

        Assert.True(flow.IsDone);
    }

    public static TheoryData<TeamEncryptionBlocker> Blockers() =>
    [
        new TeamEncryptionBlocker.NotHolder(),
        new TeamEncryptionBlocker.RotationDue(),
        new TeamEncryptionBlocker.StoppedDevice(),
        new TeamEncryptionBlocker.UnsentEdits(2),
        new TeamEncryptionBlocker.OpenConflicts(1),
        new TeamEncryptionBlocker.TooLarge([new TeamItemRef(TeamItemKind.Query, "Q-1")]),
        new TeamEncryptionBlocker.Unknown(),
    ];

    [Theory]
    [MemberData(nameof(Blockers), DisableDiscoveryEnumeration = true)]
    public async Task AnyBlockerKeepsItFromStartingUntilACheckFindsItGone(TeamEncryptionBlocker blocker)
    {
        _calls.Readiness = Ready([blocker]);
        var flow = Flow();
        await flow.CheckAsync();

        await flow.TurnOnAsync();
        Assert.True(flow.IsBlocked);
        Assert.False(flow.NeedsFirstKey);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("turn-on", StringComparison.Ordinal));

        _calls.Readiness = Ready();
        await flow.CheckAsync();
        Assert.True(flow.CanTurnOn);
    }

    [Fact]
    public async Task AnItemTooLargeIsNamedAsTheLibraryNamesIt()
    {
        var flow = Flow();
        await flow.CheckAsync();

        Assert.Equal("Big report", flow.NameOf(new TeamItemRef(TeamItemKind.Query, "q-1")));
        Assert.Null(flow.NameOf(new TeamItemRef(TeamItemKind.Folder, "F-1")));
    }

    [Fact]
    public async Task ATeamWithNoKeyTakesItsFirstOneHere()
    {
        _calls.Keys = Keys(version: null);
        _calls.Readiness = Ready([new TeamEncryptionBlocker.NotHolder()]);
        var flow = Flow();
        await flow.CheckAsync();
        Assert.True(flow.CanCreateKeys);

        _calls.Keys = Keys(version: 1);
        _calls.Readiness = Ready();
        await flow.CreateKeysAsync();

        Assert.Contains($"create {Team}", _calls.Calls);
        Assert.False(flow.NeedsFirstKey);
        Assert.True(flow.CanTurnOn);
    }

    [Fact]
    public async Task TurnOnAnywayNamesEveryPersonListed()
    {
        _calls.Readiness = Ready(people: [Ana, Ben]);
        var flow = Flow();
        await flow.CheckAsync();
        Assert.True(flow.HasPeopleAtRisk);
        Assert.Equal("Ana", flow.NameOf(Ana));
        Assert.Equal("Ben", flow.NameOf(Ben));
        Assert.Equal("ACCT-NEW", flow.NameOf(Ben with { Account = "ACCT-NEW", Name = null }));

        await flow.TurnOnAsync();

        Assert.Contains($"turn-on {Team} ACCT-ANA,ACCT-BEN", _calls.Calls);
    }

    [Fact]
    public async Task APersonFoundAtTheStartIsShownBeforeTheOwnerIsAskedAgain()
    {
        _calls.Readiness = Ready(people: [Ana]);
        _calls.ReadinessAfterStart = Ready(people: [Ana, Ben]);
        _calls.Fails["turn-on"] = SyncErrors.Of(TeamProblems.NotReady);
        var flow = Flow();
        await flow.CheckAsync();

        await flow.TurnOnAsync();

        Assert.True(flow.FoundMore);
        Assert.Null(flow.Failure);
        Assert.Equal(TeamTurnOnStep.Review, flow.Step);
        Assert.Equal(2, flow.Readiness?.People.Count);
        Assert.Contains($"turn-on {Team} ACCT-ANA", _calls.Calls);

        await flow.TurnOnAsync();
        Assert.Contains($"turn-on {Team} ACCT-ANA,ACCT-BEN", _calls.Calls);
        Assert.Equal(TeamTurnOnStep.Started, flow.Step);
    }

    [Fact]
    public async Task ACheckThatFailsOffersNothingButAnother()
    {
        _calls.Fails["readiness"] = SyncErrors.Of("sync.network");
        var flow = Flow();

        await flow.CheckAsync();
        Assert.Equal(TeamTurnOnStep.Unread, flow.Step);
        Assert.Equal("sync.network", flow.Failure?.Code);
        Assert.False(flow.CanTurnOn);

        await flow.CheckAsync();
        Assert.Equal(TeamTurnOnStep.Review, flow.Step);
        Assert.Null(flow.Failure);
    }

    [Fact]
    public async Task ASignInPageThePersonClosedSaysNothing()
    {
        var flow = Flow();
        await flow.CheckAsync();
        _calls.Fails["turn-on"] = KeyErrors.Cancelled;

        await flow.TurnOnAsync();

        Assert.Null(flow.Failure);
        Assert.True(flow.CanTurnOn);
    }

    [Fact]
    public async Task ATeamFinishedByAnotherComputerNeedsNoStart()
    {
        _calls.Readiness = Ready() with { State = TeamEncryptionState.Sealed };
        var flow = Flow();

        await flow.CheckAsync();

        Assert.True(flow.IsDone);
        Assert.False(flow.CanTurnOn);
    }

    [Fact]
    public void AfterARestoreItIsTurnedOnAgain()
    {
        Assert.True(Flow(TeamEncryptionState.Undone).IsAgain);
        Assert.False(Flow().IsAgain);
    }
}
