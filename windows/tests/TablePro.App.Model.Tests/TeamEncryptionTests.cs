using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamEncryptionTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly DateTimeOffset Now = new(2026, 12, 26, 9, 0, 0, TimeSpan.Zero);

    private readonly FakeTeamCalls _calls = new();
    private int _stepUps;

    private static TeamView View(
        TeamEncryptionState? state,
        TeamRole role = TeamRole.Owner,
        TeamAccess? access = TeamAccess.Ready,
        DateTimeOffset? requiredAfter = null,
        int unreadable = 0,
        int waiting = 0) => new(
        Team,
        "Data",
        role,
        role != TeamRole.Member,
        [],
        [],
        [],
        Encryption: state is { } known ? new TeamEncryption(known, requiredAfter) : null,
        Access: access,
        UnreadableItems: unreadable,
        WaitingItems: waiting);

    private static TeamUndecidedItem Item(
        string id,
        string digest = "d1",
        TeamUndecidedReason reason = TeamUndecidedReason.NotOnThisDevice) =>
        new(TeamItemKind.Query, "library_query", id, digest, "Orders", null, "SELECT 1", [], reason);

    private StepUpRetry StepUp() => new(_ =>
    {
        _stepUps++;
        return Task.CompletedTask;
    });

    private TeamEncryptionModel Model(TeamView view) =>
        new(view, () => Task.FromResult<ITeamCalls>(_calls), StepUp(), () => Now);

    private static TeamEncryptionRow? Row(
        TeamEncryptionState? state,
        TeamRole role = TeamRole.Owner,
        TeamConversion? conversion = null,
        DateTimeOffset? requiredAfter = null,
        int waiting = 0)
    {
        var view = View(state, role, requiredAfter: requiredAfter, waiting: waiting);
        return TeamEncryptionRow.Of(view.Encryption, KeysTeam.Of(view), conversion, Now, view.WaitingItems);
    }

    [Theory]
    [InlineData(TeamEncryptionState.Unavailable, TeamRole.Owner, TeamEncryptionLine.ServerCannot, null)]
    [InlineData(TeamEncryptionState.Off, TeamRole.Owner, TeamEncryptionLine.Off, TeamEncryptionAction.TurnOn)]
    [InlineData(TeamEncryptionState.Off, TeamRole.Admin, TeamEncryptionLine.OffAskOwner, null)]
    [InlineData(TeamEncryptionState.Sealing, TeamRole.Admin, TeamEncryptionLine.Encrypting, null)]
    [InlineData(TeamEncryptionState.Sealed, TeamRole.Owner, TeamEncryptionLine.Encrypted, null)]
    [InlineData(TeamEncryptionState.Sealed, TeamRole.Member, TeamEncryptionLine.Encrypted, null)]
    [InlineData(TeamEncryptionState.Undone, TeamRole.Owner, TeamEncryptionLine.UndoneOwner, TeamEncryptionAction.TurnOnAgain)]
    [InlineData(TeamEncryptionState.Undone, TeamRole.Admin, TeamEncryptionLine.Undone, null)]
    [InlineData(TeamEncryptionState.ServerTooOld, TeamRole.Owner, TeamEncryptionLine.ServerTooOld, null)]
    public void EachStateSaysOneThingAndOnlyTheOwnerIsOfferedToChangeIt(
        TeamEncryptionState state,
        TeamRole role,
        TeamEncryptionLine line,
        TeamEncryptionAction? action)
    {
        var row = Row(state, role);

        Assert.Equal(line, row?.Line);
        Assert.Equal(action is { } offered ? [offered] : [], row!.Actions);
    }

    [Theory]
    [InlineData(TeamEncryptionState.Off)]
    [InlineData(TeamEncryptionState.Undone)]
    public void AnEndedPlanTurnsNoEncryptionOn(TeamEncryptionState state)
    {
        var view = View(state) with { Paused = true };

        Assert.Empty(TeamEncryptionRow.Of(view.Encryption, KeysTeam.Of(view), null, Now)!.Actions);
    }

    [Fact]
    public void BeforeTheServerSaidAnythingThereIsNoRow() => Assert.Null(Row(null));

    [Theory]
    [InlineData(1, false)]
    [InlineData(-1, true)]
    public void ARequiredDateShowsWhileOffAndWarnsOncePassed(int days, bool overdue)
    {
        var row = Row(TeamEncryptionState.Off, requiredAfter: Now.AddDays(days));

        Assert.Equal(Now.AddDays(days), row?.RequiredAfter);
        Assert.Equal(overdue, row?.Overdue);
        Assert.Equal(overdue, row?.Warns);
    }

    [Theory]
    [InlineData(TeamConversionPhase.Converting, TeamEncryptionLine.Converting, TeamEncryptionAction.Pause)]
    [InlineData(TeamConversionPhase.Paused, TeamEncryptionLine.Paused, TeamEncryptionAction.Resume)]
    [InlineData(TeamConversionPhase.WaitingForNetwork, TeamEncryptionLine.WaitingForNetwork, TeamEncryptionAction.Pause)]
    [InlineData(TeamConversionPhase.Failed, TeamEncryptionLine.Stopped, TeamEncryptionAction.TryAgain)]
    public void EachPhaseShowsHowFarItGotAndTheOneThingToDo(
        TeamConversionPhase phase,
        TeamEncryptionLine line,
        TeamEncryptionAction action)
    {
        var row = Row(TeamEncryptionState.Sealing, conversion: new TeamConversion(phase, 12, 42, [], "sync.server"));

        Assert.Equal(line, row?.Line);
        Assert.Equal([action], row!.Actions);
        Assert.Equal((12, 42), row.Progress);
        Assert.Equal("sync.server", row.Code);
    }

    [Fact]
    public void ItemsThatWaitCanBeAnsweredWhileTheRestConverts()
    {
        var converting = Row(
            TeamEncryptionState.Sealing,
            conversion: new TeamConversion(TeamConversionPhase.Converting, 1, 3, [Item("Q-1")]));
        var waiting = Row(
            TeamEncryptionState.Sealing,
            conversion: new TeamConversion(TeamConversionPhase.WaitingForDecisions, 2, 3, [Item("Q-1")]));

        Assert.Equal([TeamEncryptionAction.Review, TeamEncryptionAction.Pause], converting!.Actions);
        Assert.Equal(TeamEncryptionLine.NeedsAnswers, waiting?.Line);
        Assert.Equal([TeamEncryptionAction.Review], waiting!.Actions);
        Assert.Equal(1, waiting.Undecided);
    }

    [Fact]
    public void AConversionThisComputerDoesNotRunCanBeResumedOnceItIsKnown()
    {
        var known = Row(TeamEncryptionState.Sealing, conversion: new TeamConversion(TeamConversionPhase.Paused, 0, 9, []));

        Assert.Equal(TeamEncryptionLine.ReadingProgress, Row(TeamEncryptionState.Sealing)?.Line);
        Assert.Empty(Row(TeamEncryptionState.Sealing)!.Actions);
        Assert.Equal([TeamEncryptionAction.Resume], known!.Actions);
    }

    [Fact]
    public void AFinishedConversionWaitsForTheServerBeforeItReadsAsEncrypted()
    {
        var row = Row(TeamEncryptionState.Sealing, conversion: new TeamConversion(TeamConversionPhase.Done, 3, 3, []));

        Assert.Equal(TeamEncryptionLine.Finishing, row?.Line);
        Assert.Empty(row!.Actions);
        Assert.Null(row.Progress);
    }

    [Theory]
    [InlineData(TeamRole.Owner, true)]
    [InlineData(TeamRole.Admin, false)]
    [InlineData(TeamRole.Member, false)]
    public void ASealedTeamWithItemsInTheClearIsNotCalledEncrypted(TeamRole role, bool offered)
    {
        var row = Row(TeamEncryptionState.Sealed, role, waiting: 2);

        Assert.Equal(TeamEncryptionLine.NotFullyEncrypted, row?.Line);
        Assert.Equal(2, row!.WaitingItems);
        Assert.Equal(offered ? [TeamEncryptionAction.TryAgain] : [], row.Actions);
        Assert.False(row.Warns);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(2)]
    public void AServerThatKeepsItemsInTheClearIsWarnedAbout(int waiting)
    {
        var failed = new TeamConversion(TeamConversionPhase.Failed, 3, 3, [], TeamProblems.LeftInTheClear);

        var row = Row(TeamEncryptionState.Sealed, conversion: failed, waiting: waiting);

        Assert.Equal(TeamEncryptionLine.NotFullyEncrypted, row?.Line);
        Assert.Equal(TeamProblems.LeftInTheClear, row!.Code);
        Assert.Equal([TeamEncryptionAction.TryAgain], row.Actions);
        Assert.True(row.Warns);
        Assert.True(TeamProblems.WaitsForTheOwner(row.Code));
    }

    [Fact]
    public async Task TryAgainOnASealedTeamTurnsEncryptionOnAgain()
    {
        await Model(View(TeamEncryptionState.Sealed, waiting: 2)).ResumeAsync();
        await Model(View(TeamEncryptionState.Sealing)).ResumeAsync();

        Assert.Contains($"turn-on {Team} ", _calls.Calls);
        Assert.Single(_calls.Calls, call => call.StartsWith("turn-on", StringComparison.Ordinal));
        Assert.Single(_calls.Calls, call => call.StartsWith("resume", StringComparison.Ordinal));
    }

    [Theory]
    [InlineData(TeamProblems.KeyStopped)]
    [InlineData(TeamProblems.KeyEnded)]
    [InlineData(TeamProblems.UpdateNeeded)]
    [InlineData(TeamProblems.ItemUnreadable)]
    public void AKeyThisComputerCanNotUseHoldsTheEditsHere(string code) => Assert.True(TeamProblems.Holds(code));

    [Theory]
    [InlineData(TeamAccess.Ready, TeamRole.Owner, null, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.WaitingForConfirmation, TeamRole.Member, TeamLibraryNotice.WaitingForConfirmation, TeamLibraryNoticeAction.ShowWords)]
    [InlineData(TeamAccess.NoTeamKey, TeamRole.Owner, TeamLibraryNotice.NoTeamKeyOwner, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.NoTeamKey, TeamRole.Admin, TeamLibraryNotice.NoTeamKey, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.SignInNeeded, TeamRole.Member, TeamLibraryNotice.SignIn, TeamLibraryNoticeAction.SignIn)]
    [InlineData(TeamAccess.ApprovalNeeded, TeamRole.Member, TeamLibraryNotice.ApproveComputer, TeamLibraryNoticeAction.OpenAccountKeys)]
    [InlineData(TeamAccess.RotationDue, TeamRole.Admin, TeamLibraryNotice.RotationDue, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.NoAccountKeys, TeamRole.Owner, TeamLibraryNotice.SetUpKeys, TeamLibraryNoticeAction.OpenAccountKeys)]
    [InlineData(null, TeamRole.Member, null, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.RotationDue, TeamRole.Editor, TeamLibraryNotice.RotationDue, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.RestartHeld, TeamRole.Member, TeamLibraryNotice.RestartHeld, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.KeyStopped, TeamRole.Member, TeamLibraryNotice.KeyStopped, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.KeyStopped, TeamRole.Owner, TeamLibraryNotice.KeyStopped, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.CompareWords, TeamRole.Member, TeamLibraryNotice.CompareWords, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.KeyEnded, TeamRole.Admin, TeamLibraryNotice.KeyEnded, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.KeyEnded, TeamRole.Owner, TeamLibraryNotice.KeyEndedOwner, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.UpdateNeeded, TeamRole.Owner, TeamLibraryNotice.UpdateNeeded, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.RotationBlocked, TeamRole.Admin, TeamLibraryNotice.RotationBlocked, TeamLibraryNoticeAction.OpenTeamKeys)]
    public void EachAccessSaysWhyTheItemsAreMissingAndWhatThePersonCanDo(
        TeamAccess? access,
        TeamRole role,
        TeamLibraryNotice? notice,
        TeamLibraryNoticeAction action)
    {
        var shown = TeamLibraryNotices.Of(View(TeamEncryptionState.Sealed, role, access));

        Assert.Equal(notice, shown);
        Assert.Equal(action, shown is { } kind ? TeamLibraryNotices.ActionOf(kind) : TeamLibraryNoticeAction.None);
    }

    // An approval to use this computer's credentials stays while the rows it names can't be listed.
    [Theory]
    [InlineData(TeamEncryptionState.Sealed, null, false)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.WaitingForConfirmation, true)]
    [InlineData(TeamEncryptionState.Undone, TeamAccess.ApprovalNeeded, true)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.Ready, false)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.RotationDue, false)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.RotationBlocked, false)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.KeyStopped, true)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.CompareWords, true)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.KeyEnded, true)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.UpdateNeeded, true)]
    [InlineData(TeamEncryptionState.Sealing, TeamAccess.Ready, false)]
    [InlineData(TeamEncryptionState.Sealing, TeamAccess.Ready, true, 2)]
    [InlineData(TeamEncryptionState.Sealed, TeamAccess.Ready, true, 1)]
    [InlineData(TeamEncryptionState.Off, TeamAccess.Ready, false)]
    [InlineData(null, null, false)]
    public void ATeamMissesItemsWhileSomeWaitOrThisAccountCanNotOpenThem(
        TeamEncryptionState? state,
        TeamAccess? access,
        bool misses,
        int waiting = 0) =>
        Assert.Equal(misses, TeamEncryptions.MayMissItems(View(state, access: access, waiting: waiting)));

    [Theory]
    [InlineData(TeamEncryptionState.Sealing, TeamRole.Member, TeamAccess.Ready, 3, TeamLibraryNotice.ItemsWaiting)]
    [InlineData(TeamEncryptionState.Sealed, TeamRole.Editor, TeamAccess.Ready, 1, TeamLibraryNotice.ItemsWaiting)]
    [InlineData(TeamEncryptionState.Sealing, TeamRole.Owner, TeamAccess.Ready, 3, TeamLibraryNotice.ItemsWaitingOwner)]
    [InlineData(TeamEncryptionState.Sealed, TeamRole.Admin, TeamAccess.RotationDue, 3, TeamLibraryNotice.ItemsWaiting)]
    [InlineData(
        TeamEncryptionState.Sealing,
        TeamRole.Member,
        TeamAccess.WaitingForConfirmation,
        3,
        TeamLibraryNotice.WaitingForConfirmation)]
    [InlineData(TeamEncryptionState.Sealing, TeamRole.Member, TeamAccess.Ready, 0, null)]
    [InlineData(TeamEncryptionState.Sealing, TeamRole.Owner, TeamAccess.Ready, 0, null)]
    public void ItemsHeldBackUntilTheyAreEncryptedAreSaidOnlyWhileThereAreSome(
        TeamEncryptionState state,
        TeamRole role,
        TeamAccess access,
        int waiting,
        TeamLibraryNotice? notice)
    {
        Assert.Equal(notice, TeamLibraryNotices.Of(View(state, role, access, waiting: waiting)));
        Assert.True(TeamLibraryNotices.ShowsOnConnections(TeamLibraryNotice.ItemsWaiting));
    }

    [Fact]
    public void AServerThatWentBackIsSaidBeforeTheAccess()
    {
        var waiting = TeamAccess.WaitingForConfirmation;

        Assert.Equal(TeamLibraryNotice.UndoneOwner, TeamLibraryNotices.Of(View(TeamEncryptionState.Undone)));
        Assert.Equal(
            TeamLibraryNotice.Undone,
            TeamLibraryNotices.Of(View(TeamEncryptionState.Undone, TeamRole.Editor, waiting)));
        Assert.Equal(
            TeamLibraryNotice.ServerTooOld,
            TeamLibraryNotices.Of(View(TeamEncryptionState.ServerTooOld, TeamRole.Editor, waiting)));
    }

    [Fact]
    public async Task OnlyTheOwnerReadsTheConversionAndOnlyThoseWhoManageKeysTheItemsToSendAgain()
    {
        await Model(View(TeamEncryptionState.Sealing)).LoadAsync();
        await Model(View(TeamEncryptionState.Sealed, TeamRole.Admin)).LoadAsync();
        await Model(View(TeamEncryptionState.Sealed, TeamRole.Editor)).LoadAsync();
        await Model(View(TeamEncryptionState.Sealed, access: TeamAccess.RestartHeld)).LoadAsync();
        await Model(View(TeamEncryptionState.Off)).LoadAsync();
        await Model(View(null)).LoadAsync();

        Assert.Equal([$"conversion {Team}", $"to-send-again {Team}", $"to-send-again {Team}"], _calls.Calls);
    }

    [Fact]
    public async Task TheItemsToSendAgainAreReadOnceEachTimeThePageOpens()
    {
        var model = Model(View(TeamEncryptionState.Sealed, access: null));
        int Reads() => _calls.Calls.Count(call => call.StartsWith("to-send-again", StringComparison.Ordinal));

        await model.LoadAsync();
        Assert.Equal(0, Reads());

        model.Follow(View(TeamEncryptionState.Sealed));
        await model.LoadAsync();
        await model.LoadAsync();
        Assert.Equal(1, Reads());

        await model.OpenAsync();
        Assert.Equal(2, Reads());
    }

    [Fact]
    public async Task PauseThenResumeFollowsTheCore()
    {
        _calls.Conversion = new TeamConversion(TeamConversionPhase.Converting, 1, 9, []);
        _calls.NextConversion = new TeamConversion(TeamConversionPhase.Converting, 2, 9, []);
        var model = Model(View(TeamEncryptionState.Sealing));
        await model.LoadAsync();

        Assert.True(await model.PauseAsync());
        Assert.Equal(TeamEncryptionLine.Paused, model.Row?.Line);
        Assert.True(await model.ResumeAsync());

        Assert.Equal(TeamEncryptionLine.Converting, model.Row?.Line);
        Assert.Equal((2, 9), model.Row?.Progress);
        Assert.Null(model.Work);
    }

    [Fact]
    public async Task AFailedReadKeepsWhatShowsAndAFailedActionSaysWhy()
    {
        _calls.Conversion = new TeamConversion(TeamConversionPhase.Converting, 1, 9, []);
        var model = Model(View(TeamEncryptionState.Sealing));
        await model.LoadAsync();

        _calls.Fails["conversion"] = SyncErrors.Of("sync.network");
        await model.LoadAsync();
        Assert.Equal((1, 9), model.Row?.Progress);
        Assert.Equal("sync.network", model.LoadFailure?.Code);

        _calls.Fails["pause"] = SyncErrors.Of("sync.server");
        Assert.False(await model.PauseAsync());
        Assert.Equal("sync.server", model.Failure?.Code);
        Assert.Null(model.LoadFailure);
    }

    [Fact]
    public async Task AnAnswerTheCoreTookIsNotAskedAgainWhenTheNextReadFails()
    {
        _calls.Conversion = new TeamConversion(TeamConversionPhase.WaitingForDecisions, 0, 1, [Item("Q-1")]);
        _calls.NextConversion = new TeamConversion(TeamConversionPhase.Converting, 0, 1, []);
        var model = Model(View(TeamEncryptionState.Sealing));
        await model.LoadAsync();
        _calls.Fails["conversion"] = SyncErrors.Of("sync.network");

        Assert.True(await model.DecideAsync([new TeamItemDecision("library_query", "Q-1", "d1", true)]));

        Assert.Contains($"decide {Team} library_query/Q-1/d1/True", _calls.Calls);
        Assert.Equal(TeamEncryptionLine.Converting, model.Row?.Line);
    }

    [Fact]
    public async Task AChoiceMadeUnderOneAccountNeverReachesAnother()
    {
        _calls.Conversion = new TeamConversion(TeamConversionPhase.WaitingForDecisions, 0, 1, [Item("Q-1")]);
        var model = Model(View(TeamEncryptionState.Sealing));
        await model.LoadAsync();

        _calls.Owner = new TeamLibraryOwner("https://api.tablepro.app", "acct-2");

        Assert.False(await model.DecideAsync([new TeamItemDecision("library_query", "Q-1", "d1", false)]));
        Assert.Equal("sync.team_library.other_owner", model.Failure?.Code);
    }

    [Fact]
    public async Task OnceTheTeamIsEncryptedNothingOfTheConversionShows()
    {
        _calls.Conversion = new TeamConversion(TeamConversionPhase.Converting, 1, 9, []);
        var model = Model(View(TeamEncryptionState.Sealing));
        await model.LoadAsync();

        model.Follow(View(TeamEncryptionState.Sealed));

        Assert.Null(model.Conversion);
        Assert.Equal(TeamEncryptionLine.Encrypted, model.Row?.Line);
    }

    [Fact]
    public async Task SendAgainNamesTheItemsPickedAndSaysWhatDidNotGo()
    {
        _calls.ToSendAgain = [new TeamNamedItem(new TeamItemRef(TeamItemKind.Query, "Q-1"), "Orders")];
        var model = Model(View(TeamEncryptionState.Sealed));
        await model.LoadAsync();

        _calls.Publish = new TeamPublish(1, 0, 1, TeamProblems.RotationDue);
        Assert.True(await model.SendAgainAsync([new TeamItemRef(TeamItemKind.Query, "Q-1")]));
        Assert.Equal(new TeamPublishOutcome.Waiting(TeamProblems.RotationDue), model.SentAgain);

        _calls.Publish = new TeamPublish(1, 0, 0, null);
        _calls.ToSendAgain = [];
        Assert.True(await model.SendAgainAsync([new TeamItemRef(TeamItemKind.Query, "Q-1")]));

        Assert.Null(model.SentAgain);
        Assert.Contains($"send-again {Team} Q-1", _calls.Calls);
        Assert.Empty(model.SendAgain);
    }

    [Fact]
    public async Task OnlyTheOwnerRemovesWhatARestartLeftUnreadable()
    {
        var model = Model(View(TeamEncryptionState.Sealed, unreadable: 2));
        Assert.Equal(2, model.Unreadable);
        Assert.Equal(0, Model(View(TeamEncryptionState.Sealed, TeamRole.Admin, unreadable: 2)).Unreadable);

        _calls.Fails["remove-unreadable"] = SyncErrors.Of("sync.network");
        Assert.False(await model.RemoveUnreadableAsync());
        Assert.Equal("sync.network", model.Failure?.Code);
        Assert.True(await model.RemoveUnreadableAsync());

        model.Follow(View(TeamEncryptionState.Sealed));
        Assert.Equal(0, model.Unreadable);
    }

    [Theory]
    [InlineData(null, false)]
    [InlineData(TeamEncryptionState.Unavailable, false)]
    [InlineData(TeamEncryptionState.Off, false)]
    [InlineData(TeamEncryptionState.Sealing, true)]
    [InlineData(TeamEncryptionState.Sealed, true)]
    [InlineData(TeamEncryptionState.Undone, true)]
    [InlineData(TeamEncryptionState.ServerTooOld, true)]
    public void KeysOpenALibraryOnceAnyTeamIsEncrypted(TeamEncryptionState? state, bool opens) =>
        Assert.Equal(opens, TeamEncryptions.KeysOpenALibrary([View(null), View(state, TeamRole.Member)]));

    [Theory]
    [InlineData(TeamEncryptionState.Sealed, false, UncomparedRisk.Library)]
    [InlineData(TeamEncryptionState.Sealed, true, UncomparedRisk.Library)]
    [InlineData(null, true, UncomparedRisk.Passwords)]
    [InlineData(null, false, UncomparedRisk.Trust)]
    public void AcceptingKeysUncomparedSaysWhatTheyMayOpen(TeamEncryptionState? state, bool sharesKey, UncomparedRisk risk) =>
        Assert.Equal(risk, TeamEncryptions.RiskOf([View(null), View(state, TeamRole.Member)], sharesKey));

    [Fact]
    public void NoAnswerIsChosenForTheOwner()
    {
        var decisions = new TeamItemDecisions();

        Assert.True(decisions.Follow([Item("Q-1"), Item("Q-2")]));

        Assert.All(decisions.Shown, item => Assert.Null(decisions.ChoiceOf(item)));
        Assert.False(decisions.CanApply);
        Assert.Empty(decisions.Decisions);
    }

    [Fact]
    public void OnlyTheItemsAnsweredGoWithTheCopyThatWasOnScreen()
    {
        var decisions = new TeamItemDecisions();
        decisions.Follow([Item("Q-1"), Item("Q-2", "d2"), Item("Q-3")]);

        decisions.Choose(decisions.Shown[1], keep: false);
        decisions.Choose(decisions.Shown[0], keep: false);
        decisions.Choose(decisions.Shown[0], keep: true);

        Assert.Equal((1, 1), (decisions.Keeps, decisions.Removes));
        Assert.Equal(
            [new TeamItemDecision("library_query", "Q-1", "d1", true), new TeamItemDecision("library_query", "Q-2", "d2", false)],
            decisions.Decisions);
    }

    [Fact]
    public void AnItemThatChangedLosesItsAnswerAndTheOthersKeepTheirs()
    {
        var decisions = new TeamItemDecisions();
        decisions.Follow([Item("Q-1"), Item("Q-2")]);
        decisions.Choose(decisions.Shown[0], keep: true);
        decisions.Choose(decisions.Shown[1], keep: true);

        Assert.False(decisions.Follow([Item("Q-1"), Item("Q-2")]));
        Assert.True(decisions.Follow([Item("Q-1", "d9"), Item("Q-2")]));

        Assert.Null(decisions.ChoiceOf(decisions.Shown[0]));
        Assert.True(decisions.Overtaken(decisions.Shown[0]));
        Assert.True(decisions.ChoiceOf(decisions.Shown[1]));
        Assert.False(decisions.Overtaken(decisions.Shown[1]));
    }

    [Theory]
    [InlineData(TeamUndecidedReason.Refused)]
    [InlineData(TeamUndecidedReason.SameId)]
    public void AnItemThatCannotStayCanOnlyBeRemoved(TeamUndecidedReason reason)
    {
        var decisions = new TeamItemDecisions();
        decisions.Follow([Item("Q-1")]);
        decisions.Choose(decisions.Shown[0], keep: true);

        Assert.True(decisions.Follow([Item("Q-1", reason: reason)]));
        Assert.False(decisions.CanApply);
        decisions.Choose(decisions.Shown[0], keep: true);
        Assert.False(decisions.CanApply);

        decisions.Choose(decisions.Shown[0], keep: false);
        Assert.Equal([new TeamItemDecision("library_query", "Q-1", "d1", false)], decisions.Decisions);
    }

    [Theory]
    [InlineData("quota_exceeded", true, "TeamDecisionRefused_quota_exceeded")]
    [InlineData("too_large", true, "TeamDecisionRefused_too_large")]
    [InlineData("secret_key", false, "TeamDecisionRefused_secret_key")]
    [InlineData("later", true, "TeamDecisionReason_Refused")]
    [InlineData(null, true, "TeamDecisionReason_Refused")]
    public void ARefusedItemIsTriedAgainUnlessItHoldsASecret(string? code, bool tries, string words)
    {
        var item = Item("Q-1", reason: TeamUndecidedReason.Refused) with { Code = code };

        Assert.Equal(tries, TeamItemDecisions.CanTryAgain(item));
        Assert.Equal(words, TeamItemDecisions.ReasonKey(item));
        Assert.False(TeamItemDecisions.CanTryAgain(Item("Q-1", reason: TeamUndecidedReason.SameId)));
    }

    [Theory]
    [InlineData(TeamUndecidedReason.WaitingForApproval)]
    [InlineData(TeamUndecidedReason.NotApplied)]
    [InlineData(TeamUndecidedReason.NewDestination)]
    public void AnItemTheOwnerNeverAcceptedCanStillBeKept(TeamUndecidedReason reason)
    {
        var decisions = new TeamItemDecisions();
        decisions.Follow([Item("C-1", reason: reason)]);
        Assert.Null(decisions.ChoiceOf(decisions.Shown[0]));

        decisions.Choose(decisions.Shown[0], keep: true);

        Assert.True(Assert.Single(decisions.Decisions).Keep);
    }

    [Theory]
    [InlineData(true, false)]
    [InlineData(false, true)]
    public void AKeepGivenBeforeTheDestinationWarningIsDropped(bool keep, bool stays)
    {
        var decisions = new TeamItemDecisions();
        decisions.Follow([Item("C-1")]);
        decisions.Choose(decisions.Shown[0], keep);

        Assert.True(decisions.Follow([Item("C-1") with { DestinationChanged = true }]));

        Assert.Equal(stays, decisions.CanApply);
        decisions.Choose(decisions.Shown[0], keep: true);
        Assert.False(decisions.Follow([Item("C-1") with { DestinationChanged = true }]));
        Assert.True(decisions.ChoiceOf(decisions.Shown[0]));
    }

    [Fact]
    public void EverythingAConnectionSetsShowsButWhatCanHoldAPassword()
    {
        var shown = new TeamConnectionShown(
            "mongodb", "mongodb://app:s3cret@db.example.com", "27017", null, "app", "jump", "ssh -L 1:db:2 jump", "SET ROLE x");

        Assert.Equal(
            [
                new TeamShownFact("type", "mongodb", false),
                new TeamShownFact("host", "mongodb://db.example.com", true),
                new TeamShownFact("port", "27017", false),
                new TeamShownFact("username", "app", false),
                new TeamShownFact("sshHost", "jump", false),
                new TeamShownFact("tunnelCommand", "ssh -L 1:db:2 jump", false),
                new TeamShownFact("startupCommands", "SET ROLE x", false),
            ],
            TeamShownFacts.Of(shown));
        Assert.Equal(new TeamShownFact("sshConfig.port", "22", false), TeamShownFacts.Of(new TeamMemberShown("sshConfig.port", "22")));
        Assert.Equal(new TeamShownFact("color", "", false), TeamShownFacts.Of(new TeamMemberShown("color", "")));
        Assert.Null(TeamShownFacts.Of(new TeamMemberShown("additionalFields.pgPassword", null)));
    }

    [Fact]
    public void ALongListIsAnsweredAPageAtATime()
    {
        var items = Enumerable.Range(0, TeamItemDecisions.PageSize + 3).Select(at => Item($"Q-{at}")).ToList();
        var decisions = new TeamItemDecisions();

        decisions.Follow(items);
        Assert.Equal(TeamItemDecisions.PageSize, decisions.Shown.Count);
        Assert.Equal(3, decisions.Later);

        decisions.Follow([.. items.Skip(TeamItemDecisions.PageSize)]);
        Assert.Equal(3, decisions.Shown.Count);
        Assert.Equal(0, decisions.Later);
    }

    [Fact]
    public void IdsThatDifferOnlyInCaseAreAnsweredApart()
    {
        var decisions = new TeamItemDecisions();
        decisions.Follow([Item("q-1"), Item("Q-1")]);

        decisions.Choose(decisions.Shown[0], keep: false);

        Assert.Equal("q-1", Assert.Single(decisions.Decisions).Id);
    }

    [Fact]
    public void TheConnectionsPageListsANoticeOnlyWithoutASearch()
    {
        var snapshot = new LibrarySnapshot([], [], [], []);
        TeamNoticeRow[] notices = [new(Team, "Data", TeamLibraryNotice.WaitingForConfirmation)];

        var shown = LibraryTree.Build(snapshot, null, id => id, [], notices);
        var searched = LibraryTree.Build(snapshot, "data", id => id, [], notices);

        var section = Assert.Single(shown, root => root.Kind == LibraryNodeKind.TeamLibrary);
        Assert.Equal(TeamLibraryNotice.WaitingForConfirmation, Assert.Single(section.Children).TeamNotice?.Notice);
        Assert.DoesNotContain(searched, root => root.Kind == LibraryNodeKind.TeamLibrary);
        Assert.False(TeamLibraryNotices.ShowsOnConnections(TeamLibraryNotice.RotationDue));
        Assert.True(TeamLibraryNotices.ShowsOnConnections(TeamLibraryNotice.SignIn));
    }
}
