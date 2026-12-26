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
        TeamAccess access = TeamAccess.Ready,
        DateTimeOffset? requiredAfter = null) => new(
        Team,
        "Data",
        role,
        role != TeamRole.Member,
        [],
        [],
        [],
        Encryption: state is { } known ? new TeamEncryption(known, requiredAfter) : null,
        Access: access);

    private static TeamUndecidedItem Item(string id, string digest = "d1") =>
        new(TeamItemKind.Query, "library_query", id, digest, "Orders", "SELECT 1", TeamUndecidedReason.NotOnThisDevice);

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
        bool read = true,
        DateTimeOffset? requiredAfter = null)
    {
        var view = View(state, role, requiredAfter: requiredAfter);
        return TeamEncryptionRow.Of(view.Encryption, KeysTeam.Of(view), conversion, read, Now);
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
        Assert.Equal(TeamEncryptionLine.ReadingProgress, Row(TeamEncryptionState.Sealing, read: false)?.Line);
        Assert.Empty(Row(TeamEncryptionState.Sealing, read: false)!.Actions);
        Assert.Equal([TeamEncryptionAction.Resume], Row(TeamEncryptionState.Sealing)!.Actions);
    }

    [Fact]
    public void AFinishedConversionReadsAsEncryptedBeforeTheNextPass()
    {
        var row = Row(TeamEncryptionState.Sealing, conversion: new TeamConversion(TeamConversionPhase.Done, 3, 3, []));

        Assert.Equal(TeamEncryptionLine.Encrypted, row?.Line);
        Assert.Empty(row!.Actions);
        Assert.Null(row.Progress);
    }

    [Theory]
    [InlineData(TeamAccess.Ready, TeamRole.Owner, null, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.WaitingForConfirmation, TeamRole.Member, TeamLibraryNotice.WaitingForConfirmation, TeamLibraryNoticeAction.ShowWords)]
    [InlineData(TeamAccess.NoTeamKey, TeamRole.Owner, TeamLibraryNotice.NoTeamKeyOwner, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.NoTeamKey, TeamRole.Admin, TeamLibraryNotice.NoTeamKey, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.SignInNeeded, TeamRole.Member, TeamLibraryNotice.SignIn, TeamLibraryNoticeAction.SignIn)]
    [InlineData(TeamAccess.ApprovalNeeded, TeamRole.Member, TeamLibraryNotice.ApproveComputer, TeamLibraryNoticeAction.OpenAccountKeys)]
    [InlineData(TeamAccess.RotationDue, TeamRole.Admin, TeamLibraryNotice.RotationDueManager, TeamLibraryNoticeAction.OpenTeamKeys)]
    [InlineData(TeamAccess.RotationDue, TeamRole.Editor, TeamLibraryNotice.RotationDue, TeamLibraryNoticeAction.None)]
    [InlineData(TeamAccess.RestartHeld, TeamRole.Member, TeamLibraryNotice.RestartHeld, TeamLibraryNoticeAction.OpenTeamKeys)]
    public void EachAccessSaysWhyTheItemsAreMissingAndWhatThePersonCanDo(
        TeamAccess access,
        TeamRole role,
        TeamLibraryNotice? notice,
        TeamLibraryNoticeAction action)
    {
        var shown = TeamLibraryNotices.Of(View(TeamEncryptionState.Sealed, role, access), new KeyState.Approved(1, "D"));

        Assert.Equal(notice, shown);
        Assert.Equal(action, shown is { } kind ? TeamLibraryNotices.ActionOf(kind) : TeamLibraryNoticeAction.None);
    }

    [Theory]
    [InlineData(TeamAccess.WaitingForConfirmation)]
    [InlineData(TeamAccess.ApprovalNeeded)]
    [InlineData(TeamAccess.NoTeamKey)]
    public void AnAccountWithNoKeysIsAskedToSetThemUpFirst(TeamAccess access) => Assert.Equal(
        TeamLibraryNotice.SetUpKeys,
        TeamLibraryNotices.Of(View(TeamEncryptionState.Sealed, access: access), KeyState.NoKeys.Instance));

    [Fact]
    public void AServerThatWentBackIsSaidBeforeTheAccess()
    {
        var waiting = TeamAccess.WaitingForConfirmation;

        Assert.Equal(TeamLibraryNotice.UndoneOwner, TeamLibraryNotices.Of(View(TeamEncryptionState.Undone), null));
        Assert.Equal(
            TeamLibraryNotice.Undone,
            TeamLibraryNotices.Of(View(TeamEncryptionState.Undone, TeamRole.Editor, waiting), null));
        Assert.Equal(
            TeamLibraryNotice.ServerTooOld,
            TeamLibraryNotices.Of(View(TeamEncryptionState.ServerTooOld, TeamRole.Editor, waiting), null));
    }

    [Fact]
    public async Task OnlyTheOwnerReadsTheConversionAndOnlyThoseWhoManageKeysTheItemsToSendAgain()
    {
        await Model(View(TeamEncryptionState.Sealing)).LoadAsync();
        await Model(View(TeamEncryptionState.Sealed, TeamRole.Admin)).LoadAsync();
        await Model(View(TeamEncryptionState.Sealed, TeamRole.Editor)).LoadAsync();
        await Model(View(TeamEncryptionState.Off)).LoadAsync();
        await Model(View(null)).LoadAsync();

        Assert.Equal([$"conversion {Team}", $"to-send-again {Team}", $"to-send-again {Team}"], _calls.Calls);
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
        _calls.ToSendAgain = [new TeamItem(TeamItemKind.Query, "Q-1", """{"name":"Orders"}""", null, null)];
        var model = Model(View(TeamEncryptionState.Sealed));
        await model.LoadAsync();

        _calls.Publish = new TeamPublish(1, 0, 1, TeamProblems.RotationDue);
        Assert.True(await model.SendAgainAsync([new TeamItemRef(TeamItemKind.Query, "Q-1")]));
        Assert.Equal(new TeamPublishOutcome.Waiting(TeamProblems.RotationDue), model.SentAgain);

        _calls.Publish = new TeamPublish(1, 0, 0, null);
        Assert.True(await model.SendAgainAsync([new TeamItemRef(TeamItemKind.Query, "Q-1")]));

        Assert.Null(model.SentAgain);
        Assert.Contains($"send-again {Team} Q-1", _calls.Calls);
        Assert.Equal("Orders", TeamItems.Name(Assert.Single(model.SendAgain)));
    }

    [Fact]
    public async Task ARestartOffersToRemoveWhatItLeftUnreadableUntilThatIsDone()
    {
        _calls.Preview = new TeamRestartPreview(4, 1, 2);
        var model = Model(View(TeamEncryptionState.Sealed));

        var preview = await model.PreviewRestartAsync();
        Assert.Equal(0, model.Unreadable);
        model.Restarted(preview);
        Assert.Equal(2, model.Unreadable);

        _calls.Fails["remove-unreadable"] = SyncErrors.Of("sync.network");
        Assert.False(await model.RemoveUnreadableAsync());
        Assert.Equal(2, model.Unreadable);
        Assert.True(await model.RemoveUnreadableAsync());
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
    public void AcceptingKeysUncomparedIsAskedAgainOnceAnyTeamIsEncrypted(TeamEncryptionState? state, bool asks) =>
        Assert.Equal(asks, TeamEncryptions.KeysOpenALibrary([View(null), View(state, TeamRole.Member)]));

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
