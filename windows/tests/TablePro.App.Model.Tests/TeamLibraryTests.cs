using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamLibraryTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private readonly FakeTeamCalls _calls = new();
    private string? _session = "session-1";

    private static readonly DateTimeOffset Monday = new(2026, 11, 23, 9, 0, 0, TimeSpan.Zero);

    private TeamLibraryModel Library() => new(() => Task.FromResult<ITeamCalls>(_calls), () => _session);

    private static Task<SavedQueryContents> NoQueries() => Task.FromResult(new SavedQueryContents([], []));

    private static TeamLibraryTeam Data(bool canWrite = true) => new(
        Team,
        "Data",
        canWrite ? TeamRole.Editor : TeamRole.Member,
        canWrite,
        [
            new TeamItem(
                TeamItemKind.Query,
                "Q-2",
                """{"name":"Orders by day","query":"SELECT 1","folder_client_id":"F-1","sort_order":2}""",
                "Ana",
                Monday),
            new TeamItem(TeamItemKind.Query, "Q-1", """{"name":"Top users","query":"SELECT 2","sort_order":1}""", null, null),
            new TeamItem(TeamItemKind.Folder, "F-1", """{"name":"Reports","sort_order":0}""", "Ben", Monday),
            new TeamItem(TeamItemKind.Connection, "C-1", """{"name":"Prod"}""", null, null),
            new TeamItem(TeamItemKind.Query, "Q-9", "not json", null, null),
        ]);

    [Fact]
    public async Task TheTeamsQueriesAndFoldersAreReadInOrderWithWhoLastChangedThem()
    {
        _calls.Teams = [Data()];
        var library = Library();

        await library.RefreshAsync();

        var team = Assert.Single(library.Teams);
        Assert.Equal(["Top users", "Orders by day"], team.Queries.Select(query => query.Name));
        Assert.Equal("F-1", team.Queries[1].FolderId);
        Assert.Equal("Ana", team.Queries[1].UpdatedBy);
        Assert.Equal("Reports", Assert.Single(team.Folders).Name);
        // A connection item the core could not read as a copy lists nothing.
        Assert.Empty(team.Connections);
        Assert.Equal("Ben", library.Writer(new SyncRecord(Team, "library_folder", "f-1")));
    }

    [Fact]
    public async Task APublishGoesOutOnlyUnderTheSignInTheTeamWasPickedUnder()
    {
        _calls.Teams = [Data()];
        var library = Library();
        await library.RefreshAsync();
        var picked = library.Destination(Team);

        _session = "session-2";
        var outcome = await library.PublishSavedQueriesAsync(picked, NoQueries);

        Assert.Same(TeamPublishOutcome.SignedOut.Instance, outcome);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("publish", StringComparison.Ordinal));
    }

    [Fact]
    public async Task APublishNamesTheOwnerTheTeamWasReadUnderAndAnotherOwnersEngineRefusesIt()
    {
        _calls.Teams = [Data()];
        var library = Library();
        var unread = library.Destination(Team);
        await library.RefreshAsync();
        var picked = library.Destination(Team);

        _calls.Owner = new TeamLibraryOwner("https://api.tablepro.app", "acct-2");
        var outcome = await library.PublishSavedQueriesAsync(picked, NoQueries);

        Assert.Null(unread.Owner);
        Assert.Same(TeamPublishOutcome.SignedOut.Instance, await library.PublishSavedQueriesAsync(unread, NoQueries));
        Assert.Same(TeamPublishOutcome.SignedOut.Instance, outcome);
        // The moves are read first, so nothing gets as far as the publish.
        Assert.Contains("moves refused", _calls.Calls);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("publish", StringComparison.Ordinal));
    }

    [Fact]
    public async Task AnEngineWithNoOwnerReadsNothing()
    {
        _calls.Owner = null;
        _calls.Teams = [Data()];
        var library = Library();

        await library.RefreshAsync();

        Assert.Empty(library.Teams);
        Assert.Equal(TeamLibraryModel.NoOwner.Code, library.LoadFailure?.Code);
        Assert.Empty(_calls.Calls);
    }

    [Fact]
    public async Task APublishToATeamThisAccountReadsOnlyIsRefusedBeforeItGoes()
    {
        _calls.Teams = [Data(canWrite: false)];
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Same(TeamPublishOutcome.NotWritable.Instance, outcome);
    }

    [Fact]
    public async Task EveryPublishOutcomeIsTheEnginesAnswer()
    {
        _calls.Teams = [Data()];
        var library = Library();
        await library.RefreshAsync();
        var contents = new SavedQueryContents(
            [new StoredSavedQuery(Guid.NewGuid(), "Top users", "SELECT 2", null, null, null, 1)],
            [new StoredSavedQueryFolder(Guid.NewGuid(), "Reports", null, null, 0)]);

        var published = await library.PublishSavedQueriesAsync(library.Destination(Team), () => Task.FromResult(contents));

        Assert.Equal(new TeamPublishOutcome.Published(2), published);
        Assert.Contains($"publish {Team} 1 folders 1 queries", _calls.Calls);
        Assert.Same(TeamPublishOutcome.Unchanged.Instance, TeamLibraryModel.Outcome(new TeamPublish(0, 0, 0, null)));
        Assert.Equal(new TeamPublishOutcome.Conflicts(1), TeamLibraryModel.Outcome(new TeamPublish(1, 1, 0, null)));
        Assert.Equal(
            new TeamPublishOutcome.Queued("sync.network"),
            TeamLibraryModel.Outcome(new TeamPublish(0, 0, 1, "sync.network")));
        Assert.Equal(
            new TeamPublishOutcome.Failed("sync.validation_failed"),
            TeamLibraryModel.Outcome(new TeamPublish(0, 0, 1, "sync.validation_failed")));
    }

    [Fact]
    public async Task ADeletionNamesItsItemsAndIsRefusedForAReader()
    {
        TeamItemRef[] items = [new(TeamItemKind.Query, "Q-1"), new(TeamItemKind.Query, "Q-2")];
        _calls.Teams = [Data()];
        var library = Library();
        await library.RefreshAsync();

        var deleted = await library.RemoveAsync(library.Destination(Team), items);

        Assert.Equal(new TeamPublishOutcome.Published(2), deleted);
        Assert.Contains($"remove {Team} Q-1,Q-2", _calls.Calls);

        var before = _calls.Calls.Count;
        _calls.Teams = [Data(canWrite: false)];
        await library.RefreshAsync();

        Assert.Same(TeamPublishOutcome.NotWritable.Instance, await library.RemoveAsync(library.Destination(Team), items));
        Assert.DoesNotContain(_calls.Calls.Skip(before), call => call.StartsWith("remove", StringComparison.Ordinal));
    }

    [Fact]
    public void EverySavedQueryAndFolderGoesUpWithUpperCaseIds()
    {
        var folder = Guid.NewGuid();
        var connection = Guid.NewGuid();
        var contents = new SavedQueryContents(
            [new StoredSavedQuery(Guid.Empty, "Top", "SELECT 1", string.Empty, connection, folder, 3)],
            [new StoredSavedQueryFolder(folder, "Reports", connection, null, 0)]);

        var (folders, queries) = TeamItems.Edits(contents, new HashSet<QueryItemKey>());

        var query = Assert.Single(queries);
        Assert.Equal(folder.ToString().ToUpperInvariant(), query.FolderId);
        Assert.Equal(connection.ToString().ToUpperInvariant(), query.ConnectionId);
        Assert.Null(query.Keyword);
        Assert.Null(Assert.Single(folders).ParentId);
    }

    [Fact]
    public async Task AConflictAPullReplacedIsShownAgainWithWhy()
    {
        var record = new SyncRecord(Team, "library_query", "Q-1");
        var conflict = new TeamConflict(record, ["name"], "\"Mine\"", "\"Theirs\"", "ab");
        _calls.Conflicts.Add(conflict);
        _calls.Fails["resolve"] = SyncErrors.Of("sync.changed");
        var library = Library();
        await library.RefreshAsync();

        await library.ResolveAsync(conflict, ConflictChoice.KeepMine);
        var failure = library.ConflictFailure;
        await library.ResolveAsync(conflict, ConflictChoice.KeepTheirs);

        Assert.Equal("sync.changed", failure?.Error.Code);
        Assert.Empty(library.Conflicts);
        Assert.Null(library.ConflictFailure);
        Assert.Contains("resolve Q-1 KeepTheirs", _calls.Calls);
    }

    [Fact]
    public async Task SignOutAsksAboutUnsentEditsUploadsAndAsksAgainWhenTheyStay()
    {
        _calls.Unsent.Add(new UnsentTeamEdit(Team, new TeamItemRef(TeamItemKind.Query, "Q-1"), "Top users", false,
            UnsentTeamEditState.Pending, null));
        _calls.UploadSends = false;
        var asked = new List<TeamSignOutQuestion>();
        var answers = new Queue<TeamSignOutAnswer>([TeamSignOutAnswer.Upload, TeamSignOutAnswer.Discard]);

        var proceed = await TeamSignOut.SettleUnsentAsync(_calls, _calls.Owner!, question =>
        {
            asked.Add(question);
            return Task.FromResult(answers.Dequeue());
        });

        Assert.True(proceed);
        Assert.Equal(["Top users"], asked[0].Names!);
        Assert.Null(asked[0].UploadFailure);
        Assert.Equal("sync.team_library.not_pulled", asked[1].UploadFailure);
        // Discard leaves them to the delete after the sign-out.
        Assert.Equal(["unsent", "sync now", "unsent"], _calls.Calls);
    }

    [Fact]
    public async Task SignOutUploadsWhatATeamCanTakeAndThenAsksAboutTheLostOnes()
    {
        var item = new TeamItemRef(TeamItemKind.Connection, "C-1");
        _calls.Unsent.Add(new UnsentTeamEdit("lost", item, "Shop", false, UnsentTeamEditState.Refused,
            "sync.team_library.unknown_team"));
        _calls.Unsent.Add(new UnsentTeamEdit(Team, item, "Orders", false, UnsentTeamEditState.Pending, null));
        var asked = new List<TeamSignOutQuestion>();
        var answers = new Queue<TeamSignOutAnswer>([TeamSignOutAnswer.Upload, TeamSignOutAnswer.Cancel]);

        var proceed = await TeamSignOut.SettleUnsentAsync(_calls, _calls.Owner!, question =>
        {
            asked.Add(question);
            return Task.FromResult(answers.Dequeue());
        });

        Assert.False(proceed);
        Assert.Equal([true, false], asked.Select(question => question.CanUpload));
        Assert.Equal(["Shop"], asked[1].Names!);
        Assert.True(asked[1].AreLost);
        Assert.Null(asked[1].UploadFailure);
    }

    // None left means the account was back in the team and the pass sent them.
    [Theory]
    [InlineData(null, "sync.team_library.unknown_team", false)]
    [InlineData(null, null, true)]
    [InlineData("sync.network", "sync.team_library.unknown_team", false)]
    public async Task SignOutLooksOnceMoreBeforeItSaysEditsAreLost(string? fails, string? code, bool canUpload)
    {
        UnsentTeamEdit Edit(string? refused) => new(
            Team,
            new TeamItemRef(TeamItemKind.Query, "Q-1"),
            "Top users",
            false,
            refused is null ? UnsentTeamEditState.Waiting : UnsentTeamEditState.Refused,
            refused);
        _calls.Unsent.Add(Edit("sync.team_library.unknown_team"));
        _calls.UnsentAfterSyncNow = [Edit(code)];
        if (fails is not null)
        {
            _calls.Fails["sync"] = SyncErrors.Of(fails);
        }

        var asked = new List<TeamSignOutQuestion>();
        var proceed = await TeamSignOut.SettleUnsentAsync(_calls, _calls.Owner!, question =>
        {
            asked.Add(question);
            return Task.FromResult(TeamSignOutAnswer.Cancel);
        });

        Assert.False(proceed);
        var question = Assert.Single(asked);
        Assert.Equal((canUpload, !canUpload), (question.CanUpload, question.AreLost));
        Assert.Null(question.UploadFailure);
        Assert.Equal(["unsent", "sync now", "unsent"], _calls.Calls);
    }

    [Fact]
    public async Task SignOutAsksNothingOnceThePassSentWhatSeemedLost()
    {
        _calls.Unsent.Add(new UnsentTeamEdit(Team, new TeamItemRef(TeamItemKind.Query, "Q-1"), "Top users", false,
            UnsentTeamEditState.Refused, "sync.team_library.unknown_team"));
        _calls.UnsentAfterSyncNow = [];

        Assert.True(await TeamSignOut.SettleUnsentAsync(
            _calls, _calls.Owner!, _ => throw new InvalidOperationException("asked")));
    }

    [Fact]
    public async Task ADiscardChosenUnderOneOwnerDiscardsNothingOnceAnotherShows()
    {
        var library = Library();
        await library.RefreshAsync();
        var chosen = library.Owner!;

        _calls.Owner = new TeamLibraryOwner("https://api.tablepro.app", "acct-2");
        await library.RefreshAsync();
        var refused = await library.DiscardAsync(null, chosen);
        var discarded = await library.DiscardAsync(null, library.Owner!);

        Assert.Equal(KeyErrors.Changed.Code, refused?.Code);
        Assert.Null(discarded);
        Assert.Single(_calls.Calls, call => call.StartsWith("discard", StringComparison.Ordinal));
    }

    [Fact]
    public async Task SignOutAsksEvenWhenTheEditsCouldNotBeListed()
    {
        _calls.Fails["unsent"] = SyncErrors.Of("sync.state_io");
        TeamSignOutQuestion? asked = null;

        var kept = await TeamSignOut.SettleUnsentAsync(_calls, _calls.Owner!, question =>
        {
            asked = question;
            return Task.FromResult(TeamSignOutAnswer.Cancel);
        });

        Assert.False(kept);
        Assert.NotNull(asked);
        Assert.Null(asked.Names);
        Assert.True(asked.CanUpload);
    }

    [Theory]
    [InlineData("sync.state.wrong_identity")]
    [InlineData("sync.state.integrity")]
    public async Task SignOutOffersNoUploadWhenThisComputersSyncDataCannotBeRead(string code)
    {
        _calls.Fails["unsent"] = SyncErrors.Of(code);
        TeamSignOutQuestion? asked = null;

        var proceed = await TeamSignOut.SettleUnsentAsync(_calls, _calls.Owner!, question =>
        {
            asked = question;
            return Task.FromResult(TeamSignOutAnswer.Discard);
        });

        Assert.True(proceed);
        Assert.NotNull(asked);
        Assert.Null(asked.Names);
        Assert.Equal(code, asked.ListFailure);
        Assert.False(asked.CanUpload);
        Assert.Equal(["unsent"], _calls.Calls);
    }

    [Fact]
    public async Task SignOutWithNothingUnsentAsksNothingAndCancelKeepsTheSignIn()
    {
        var owner = _calls.Owner!;
        var nothing = await TeamSignOut.SettleUnsentAsync(_calls, owner, _ => Task.FromResult(TeamSignOutAnswer.Cancel));
        _calls.Unsent.Add(new UnsentTeamEdit(Team, new TeamItemRef(TeamItemKind.Folder, "F-1"), null, true,
            UnsentTeamEditState.Refused, "sync.validation_failed"));
        var kept = await TeamSignOut.SettleUnsentAsync(_calls, owner, _ => Task.FromResult(TeamSignOutAnswer.Cancel));
        _calls.Fails["delete"] = SyncErrors.Of("sync.team_library.delete_failed");
        var deleted = await TeamSignOut.DeleteDataAsync(_calls, owner);

        Assert.True(nothing);
        Assert.False(kept);
        Assert.Equal("sync.team_library.delete_failed", deleted?.Code);
        Assert.Equal("F-1", TeamLibraryModel.Name(_calls.Unsent[0]));
    }

    [Fact]
    public void AConflictSaysWhichSideDeletedAndShowsEachFieldsValue()
    {
        var record = new SyncRecord(Team, "library_query", "Q-1");
        var both = new TeamConflict(record, ["query"], """{"name":"Top","query":"SELECT 1","sort_order":2}""",
            """{"name":"Top","query":"SELECT 2"}""", "ab");
        var deleted = both with { Theirs = null };
        var gone = both with { Mine = null };

        Assert.Equal(TeamConflictCase.BothChanged, TeamConflicts.Case(both));
        Assert.Equal(TeamConflictCase.DeletedFromTeam, TeamConflicts.Case(deleted));
        Assert.Equal(TeamConflictCase.ChangedAfterYouDeleted, TeamConflicts.Case(gone));
        Assert.Equal("Top", TeamConflicts.Name(gone));
        Assert.Equal("SELECT 1", TeamConflicts.Value(both.Mine, "query"));
        Assert.Equal("2", TeamConflicts.Value(both.Mine, "sort_order"));
        Assert.Null(TeamConflicts.Value(both.Theirs, "sort_order"));
        Assert.Null(TeamConflicts.Value("not json", "query"));
    }

    // A plan without Team Library still shows the personal conflicts, and a choice reads only them again.
    [Fact]
    public async Task WithoutTeamLibraryOnlyTheConflictsAreReadAndAChoiceReadsThemAgain()
    {
        _calls.Conflicts.Add(new TeamConflict(new SyncRecord("personal", "connection", "C-1"), ["host"],
            """{"name":"Prod","host":"a"}""", """{"name":"Prod","host":"b"}""", "ab"));
        var library = Library();

        await library.RefreshConflictsAsync();
        var shown = library.Conflicts.Count;
        await library.ResolveAsync(library.Conflicts[0], ConflictChoice.KeepMine);

        Assert.Equal(1, shown);
        Assert.Empty(library.Conflicts);
        Assert.Null(library.Owner);
        Assert.Equal(["conflicts", "resolve C-1 KeepMine", "conflicts"], _calls.Calls);
    }

    [Fact]
    public async Task AnEndedPlanKeepsWhatIsThereAndTakesNoChange()
    {
        _calls.Teams = [Data()];
        var ended = true;
        var library = new TeamLibraryModel(
            () => Task.FromResult<ITeamCalls>(_calls),
            () => _session,
            planEnded: () => ended);

        await library.RefreshAsync();

        Assert.NotEmpty(Assert.Single(library.Teams).Queries);
        Assert.True(library.Teams[0].Paused);
        Assert.Empty(library.WritableTeams);
        Assert.False(library.CanEdit(Team));

        ended = false;
        await library.RefreshAsync();
        Assert.Single(library.WritableTeams);
    }

    [Fact]
    public async Task AConflictsOnlyReadNeverDropsAWholeReadUnderWay()
    {
        _calls.Teams = [Data()];
        var held = new TaskCompletionSource<ITeamCalls>();
        var first = true;
        var library = new TeamLibraryModel(
            () =>
            {
                var calls = first ? held.Task : Task.FromResult<ITeamCalls>(_calls);
                first = false;
                return calls;
            },
            () => _session);

        var whole = library.RefreshAsync();
        await library.RefreshConflictsAsync();
        held.SetResult(_calls);
        await whole;

        Assert.Single(library.Teams);
        Assert.NotNull(library.Owner);
    }

    [Fact]
    public async Task AChoiceThatFailsTellsTheViewsEvenWhenTheConflictsDoNotReadAgain()
    {
        _calls.Conflicts.Add(new TeamConflict(new SyncRecord("personal", "connection", "C-1"), ["host"], "{}", "{}", "ab"));
        var library = Library();
        await library.RefreshConflictsAsync();
        _calls.Fails["resolve"] = SyncErrors.Of("sync.validation_failed");
        _calls.Fails["conflicts"] = SyncErrors.Of("sync.transport");
        var last = (Resolving: (SyncRecord?)null, Failure: (string?)null);
        library.Changed += (_, _) => last = (library.Resolving, library.ConflictFailure?.Error.Code);

        await library.ResolveAsync(library.Conflicts[0], ConflictChoice.KeepMine);

        Assert.Equal(((SyncRecord?)null, "sync.validation_failed"), last);
        Assert.Single(library.Conflicts);
    }

    [Fact]
    public async Task ASignOutEndsThePersonalConflictsShown()
    {
        _calls.Conflicts.Add(new TeamConflict(new SyncRecord("personal", "connection", "C-1"), ["host"], "{}", "{}", "ab"));
        var library = Library();
        await library.RefreshConflictsAsync();

        _session = null;
        await library.RefreshConflictsAsync();

        Assert.Empty(library.Conflicts);
    }

    // TablePro Sync chosen again after Off can open a conflict on a personal record (core ADR 0104), which names no team.
    [Fact]
    public void APersonalConflictTakesThePersonalWordsAndATeamOneTheTeamWords()
    {
        var team = new TeamConflict(new SyncRecord(Team, "library_query", "Q-1"), ["query"], "{}", "{}", "ab");
        var personal = team with { Record = new SyncRecord("personal", "connection", "C-1") };
        var deleted = personal with { Theirs = null };

        Assert.False(TeamConflicts.Personal(team));
        Assert.True(TeamConflicts.Personal(personal));
        Assert.Equal("TeamConflictTitle_BothChanged", TeamConflicts.TitleKey(team));
        Assert.Equal("TeamConflictMessage_BothChanged", TeamConflicts.MessageKey(team));
        Assert.Equal("TeamConflictTheirs", TeamConflicts.TheirsKey(team));
        Assert.Equal("PersonalConflictTitle_BothChanged", TeamConflicts.TitleKey(personal));
        Assert.Equal("PersonalConflictMessage_DeletedFromTeam", TeamConflicts.MessageKey(deleted));
        Assert.Equal("PersonalConflictTheirs", TeamConflicts.TheirsKey(personal));
    }

    private static TeamLibraryTeam Encrypted(TeamRole role, TeamAccess access, TeamEncryptionState state) =>
        Data() with { Role = role, Items = [], Encryption = new TeamEncryption(state), Access = access };

    [Fact]
    public async Task TheOwnersFirstPublishToAnEncryptedTeamCreatesItsKeysFirst()
    {
        _calls.Teams = [Encrypted(TeamRole.Owner, TeamAccess.NoTeamKey, TeamEncryptionState.Sealed)];
        _calls.Fails["create"] = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge([], null) };
        var library = new TeamLibraryModel(
            () => Task.FromResult<ITeamCalls>(_calls),
            () => _session,
            new StepUpRetry(_ => Task.CompletedTask));
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(new TeamPublishOutcome.Published(2), outcome);
        Assert.Equal(
            [$"create {Team}", $"create {Team}", $"publish {Team} 0 folders 0 queries"],
            _calls.Calls.Where(call => call.StartsWith("create", StringComparison.Ordinal)
                || call.StartsWith("publish", StringComparison.Ordinal)));
    }

    [Fact]
    public async Task ClosingTheSignInPageOfTheFirstKeyPublishesNothingAndSaysNothing()
    {
        _calls.Teams = [Encrypted(TeamRole.Owner, TeamAccess.NoTeamKey, TeamEncryptionState.Sealed)];
        _calls.Fails["create"] = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge([], null) };
        var library = new TeamLibraryModel(
            () => Task.FromResult<ITeamCalls>(_calls),
            () => _session,
            new StepUpRetry(_ => Task.FromException(new OperationCanceledException())));
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(TeamPublishOutcome.Cancelled.Instance, outcome);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("publish", StringComparison.Ordinal));
    }

    [Fact]
    public async Task AFirstKeyThatCouldNotBeMadeSendsNothing()
    {
        _calls.Teams = [Encrypted(TeamRole.Owner, TeamAccess.NoTeamKey, TeamEncryptionState.Sealed)];
        _calls.Fails["create"] = SyncErrors.Of("sync.network");
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(new TeamPublishOutcome.Failed("sync.network"), outcome);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("publish", StringComparison.Ordinal));
    }

    [Fact]
    public async Task AFirstKeyAnotherComputerMadeLetsThePublishGoOn()
    {
        _calls.Teams = [Encrypted(TeamRole.Owner, TeamAccess.NoTeamKey, TeamEncryptionState.Sealed)];
        _calls.Fails["create"] = SyncErrors.Of("sync.rejected") with { Sync = new SyncFailure.Rejected("create_only") };
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(new TeamPublishOutcome.Published(2), outcome);
    }

    [Theory]
    [InlineData(TeamEncryptionState.Off, true)]
    [InlineData(TeamEncryptionState.Unavailable, false)]
    public async Task WhetherTheOwnerCanTurnItOnIsReadAfterThePublishWasRefused(TeamEncryptionState now, bool canTurnOn)
    {
        var before = canTurnOn ? TeamEncryptionState.Unavailable : TeamEncryptionState.Off;
        _calls.Teams = [Encrypted(TeamRole.Owner, TeamAccess.Ready, before)];
        _calls.Fails["publish"] = SyncErrors.Of(TeamProblems.EncryptionOff);
        var library = Library();
        await library.RefreshAsync();
        _calls.Teams = [Encrypted(TeamRole.Owner, TeamAccess.Ready, now)];

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(new TeamPublishOutcome.NeedsEncryption(canTurnOn), outcome);
    }

    [Fact]
    public async Task AnEditorsPublishToATeamWithNoKeyWaitsForTheOwner()
    {
        _calls.Teams = [Encrypted(TeamRole.Editor, TeamAccess.NoTeamKey, TeamEncryptionState.Sealed)];
        _calls.Publish = new TeamPublish(1, 0, 1, TeamProblems.NoTeamKey);
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(new TeamPublishOutcome.Waiting(TeamProblems.NoTeamKey), outcome);
        Assert.DoesNotContain($"create {Team}", _calls.Calls);
    }

    [Theory]
    [InlineData(TeamRole.Owner, true)]
    [InlineData(TeamRole.Editor, false)]
    public async Task APublishToAnEmptyUnencryptedTeamAsksForEncryption(TeamRole role, bool canTurnOn)
    {
        _calls.Teams = [Encrypted(role, TeamAccess.Ready, TeamEncryptionState.Off)];
        _calls.Fails["publish"] = SyncErrors.Of(TeamProblems.EncryptionOff);
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishSavedQueriesAsync(library.Destination(Team), NoQueries);

        Assert.Equal(new TeamPublishOutcome.NeedsEncryption(canTurnOn), outcome);
    }

    [Theory]
    [InlineData(TeamProblems.EncryptionOff)]
    [InlineData(TeamProblems.NoTeamKey)]
    [InlineData(TeamProblems.NotConfirmed)]
    [InlineData(TeamProblems.RotationDue)]
    [InlineData(TeamProblems.SealingUndone)]
    [InlineData(TeamProblems.ServerTooOld)]
    public async Task EditsHeldUntilSomeoneActsSayWhy(string code)
    {
        _calls.Teams = [Data()];
        _calls.Unsent.Add(new UnsentTeamEdit(
            Team, new TeamItemRef(TeamItemKind.Query, "Q-1"), "Top users", false, UnsentTeamEditState.Pending, null));
        _calls.Statuses = [new TeamScopeStatus(Team, null, false, false, code)];
        var library = Library();

        await library.RefreshAsync();
        Assert.Equal(code, library.UnsentProblem);
        Assert.Equal(new TeamPublishOutcome.Waiting(code), TeamLibraryModel.Outcome(new TeamPublish(1, 0, 1, code)));

        _calls.Statuses = [new TeamScopeStatus(Team, null, false, false, "sync.network")];
        await library.RefreshAsync();
        Assert.Null(library.UnsentProblem);
    }
}
