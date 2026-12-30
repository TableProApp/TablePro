using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryTabTeamTests
{
    private readonly QueryMoveFixture _teams = new();
    private readonly FakeQueryView _view = new();
    private readonly FakeTeamView _teamView;

    public QueryTabTeamTests() => _teamView = new FakeTeamView(_view);

    private QueryTab Tab(TeamQueryOrigin? origin = null, string? text = null)
    {
        origin ??= TeamQueryOrigin.Of(_teams.Library.Query(QueryMoveFixture.Acme, "q-3")!);
        _view.WholeText = text ?? origin.Query;
        return new QueryTab(
            "Query 1",
            new FakeSession(),
            _view,
            new FakeResults(),
            DataModel.Relational,
            () => new AppSettings(),
            files: _teamView,
            teamQuery: origin,
            teams: _teams.Library,
            teamView: _teamView);
    }

    private void Type(QueryTab tab, string text)
    {
        _view.WholeText = text;
        tab.TextEdited();
    }

    // The library shows a save at once, sent or not, and lists the edit while it waits.
    private void LibraryShows(string sql, UnsentTeamEditState? unsent = null, string? code = null, string name = "Loose")
    {
        _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, [QueryMoveFixture.Query("Q-3", name, sql)])];
        _teams.Calls.Unsent.Clear();
        if (unsent is { } state)
        {
            _teams.Calls.Unsent.Add(new UnsentTeamEdit(
                QueryMoveFixture.Acme,
                new TeamItemRef(TeamItemKind.Query, "Q-3"),
                name,
                false,
                state,
                code));
        }
    }

    [Fact]
    public async Task SaveChangesTheTeamsQuery()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Assert.Equal("Loose", tab.Title);
        Assert.False(tab.CanRename);
        Assert.False(tab.IsDirty);
        Type(tab, "SELECT 33");
        Assert.True(tab.HasUnsavedChanges);
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query);

        Assert.True(await tab.SaveAsync());

        var (opened, edited) = Assert.Single(_teams.Calls.Saved);
        Assert.Equal(("Q-3", "SELECT 3"), (opened.Id, opened.Query));
        Assert.Equal(("Q-3", "SELECT 33"), (edited.Id, edited.Query));
        Assert.False(tab.IsDirty);
        Assert.Null(tab.FilePath);
        Assert.Empty(_teamView.Waits);
    }

    [Fact]
    public async Task ASaveThatWaitsSaysSoAndTheNextOneIsComparedWithIt()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        _teams.Calls.Publish = new TeamPublish(1, 0, 1, "sync.network");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Pending);

        Type(tab, "SELECT 33");
        Assert.True(await tab.SaveAsync());
        Type(tab, "SELECT 333");
        Assert.True(await tab.SaveAsync());

        Assert.Equal<string?>(["sync.network", "sync.network"], _teamView.Waits);
        Assert.Equal(["SELECT 3", "SELECT 33"], _teams.Calls.Saved.Select(save => save.Opened.Query));
        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task AConflictLeftUndecidedKeepsTheTabUnsavedAndShowsAgain()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.Publish = new TeamPublish(1, 1, 0, null);
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Conflict);

        Assert.False(await tab.SaveAsync());
        Assert.True(tab.IsDirty);
        // The core plans nothing for what it already holds, and says so with no count at all.
        _teams.Calls.Publish = new TeamPublish(0, 0, 0, null);
        Assert.False(await tab.SaveAsync());
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();

        Assert.Equal(2, _teamView.ConflictsShown);
        Assert.True(tab.IsDirty);
        Assert.Equal("SELECT 33", _view.WholeText);
    }

    [Fact]
    public async Task ARefusalIsShownAgainAtTheNextSave()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Refused, "too_large");

        Assert.False(await tab.SaveAsync());
        _teams.Calls.Publish = new TeamPublish(0, 0, 0, null);
        Assert.False(await tab.SaveAsync());

        Assert.Equal<(string, string)>([("too_large", "SELECT 33"), ("too_large", "SELECT 33")], _teamView.Failures);
        Assert.True(tab.IsDirty);
        Assert.False(await tab.ConfirmCloseAsync(offerSave: true));
    }

    [Fact]
    public async Task AConflictSettledForTheTabsTextLeavesItSaved()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Conflict);
        _teamView.Resolves = async () =>
        {
            LibraryShows("SELECT 33");
            await _teams.Library.RefreshAsync();
        };

        Assert.True(await tab.SaveAsync());

        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task AConflictSettledForTheTeamsTextKeepsThePersonsAndStartsFromTheTeams()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Conflict);
        _teamView.Resolves = async () =>
        {
            LibraryShows("SELECT 0");
            await _teams.Library.RefreshAsync();
        };

        Assert.False(await tab.SaveAsync());

        Assert.Equal("SELECT 33", _view.WholeText);
        Assert.Equal("SELECT 0", tab.TeamQuery?.Query);
        Assert.True(tab.IsDirty);
    }

    [Fact]
    public async Task ACleanTabTakesATeammatesVersionAndADirtyOneKeepsItsOwn()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        LibraryShows("SELECT 4", name: "Renamed");
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();
        Assert.Equal(("SELECT 4", "Renamed"), (_view.WholeText, tab.Title));
        Assert.False(tab.IsDirty);

        Type(tab, "SELECT 44");
        LibraryShows("SELECT 5");
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();

        Assert.Equal("SELECT 44", _view.WholeText);
        Assert.Equal("SELECT 4", tab.TeamQuery?.Query);
        Assert.True(tab.IsDirty);
    }

    [Fact]
    public async Task ARestoredTabFollowsTheLibraryOnceItIsRead()
    {
        var origin = new TeamQueryOrigin { TeamId = QueryMoveFixture.Acme, Id = "q-3", Name = "Loose", Query = "SELECT old" };
        var tab = Tab(origin);
        tab.FollowTeamQuery();
        Assert.Equal("SELECT old", _view.WholeText);

        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();

        Assert.Equal("SELECT 3", _view.WholeText);
        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task ASaveWhoseEndCannotBeReadLeavesTheTabUnsavedUntilTheLibraryShowsIt()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited =>
        {
            LibraryShows(edited.Query);
            _teams.Calls.Fails["unsent"] = SyncErrors.Of("sync.storage");
        };

        Assert.False(await tab.SaveAsync());
        Assert.Equal<(string, string)>([("sync.storage", "SELECT 33")], _teamView.Failures);
        Assert.True(tab.IsDirty);

        // The library has that text by now, so the next save starts from it.
        _teams.Calls.Fails.Remove("unsent");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query);
        Type(tab, "SELECT 333");
        Assert.True(await tab.SaveAsync());
        Assert.Equal(["SELECT 3", "SELECT 33"], _teams.Calls.Saved.Select(save => save.Opened.Query));
        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task AfterARefusalTheNextSaveStartsFromWhatTheLibraryShows()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Refused, "quota_exceeded");
        Assert.False(await tab.SaveAsync());

        Type(tab, "SELECT 333");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query);
        Assert.True(await tab.SaveAsync());

        Assert.Equal(["SELECT 3", "SELECT 33"], _teams.Calls.Saved.Select(save => save.Opened.Query));
        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task SavesThatCannotGoUpShareOneReadOfTheLibrary()
    {
        _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, role: TeamRole.Member)];
        await _teams.Library.RefreshAsync();
        var edit = TeamQueryOrigin.Of(_teams.Library.Query(QueryMoveFixture.Acme, "Q-3")!).Edit();
        (TeamQueryEdit, TeamQueryEdit)? Edited() => (edit, edit with { Query = "x" });
        var reads = _teams.Calls.Calls.Count(call => call == "teams");
        _teams.Calls.ReadGate = new TaskCompletionSource();

        var one = _teams.Library.SaveQueryAsync(QueryMoveFixture.Acme, Edited);
        var other = _teams.Library.SaveQueryAsync(QueryMoveFixture.Acme, Edited);
        _teams.Calls.ReadGate.SetResult();

        Assert.Equal(new TeamSaveOutcome.Failed(TeamLibraryModel.NotWritable), await one);
        Assert.Equal(new TeamSaveOutcome.Failed(TeamLibraryModel.NotWritable), await other);
        Assert.Equal(reads + 1, _teams.Calls.Calls.Count(call => call == "teams"));
    }

    [Fact]
    public async Task AQueryTheTeamNoLongerHasIsNotWrittenBackAndItsTextStays()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.Gone.Add("Q-3");

        Assert.False(await tab.SaveAsync());

        Assert.Empty(_teams.Calls.Saved);
        Assert.Equal<(string, string)>([(TeamLibraryModel.ItemGone, "SELECT 33")], _teamView.Failures);
        Assert.True(tab.IsDirty);
        Assert.NotNull(tab.TeamQuery);
    }

    [Fact]
    public async Task SavingAGoneQueryAsANewOneTakesTheTextOfThatMomentAndOnlyThenLetsGo()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.Gone.Add("Q-3");
        var asked = new TaskCompletionSource();
        _teamView.Keeping = () => asked.Task;
        _teamView.Keeps = true;

        var closing = tab.ConfirmCloseAsync(offerSave: true);
        Assert.NotNull(tab.TeamQuery);
        Assert.True(tab.IsDirty);
        Type(tab, "SELECT 333");
        asked.SetResult();

        Assert.True(await closing);
        Assert.Equal<(string, string)>([(TeamLibraryModel.ItemGone, "SELECT 333")], _teamView.Failures);
        Assert.Null(tab.TeamQuery);
        Assert.False(tab.IsDirty);
    }

    // The core refuses a whole call for one query that is gone, and writes nothing.
    [Fact]
    public async Task OfThreeTabsSavedTogetherAGoneQueryHoldsBackOnlyItsOwn()
    {
        await _teams.Library.RefreshAsync();
        _teams.Calls.Gone.Add("Q-2");
        var tabs = Enumerable.Range(1, 3).Select(number =>
        {
            var id = $"Q-{number}";
            var view = new FakeQueryView();
            var teamView = new FakeTeamView(view);
            var origin = TeamQueryOrigin.Of(_teams.Library.Query(QueryMoveFixture.Acme, id)!);
            view.WholeText = "SELECT " + id;
            return (View: view, TeamView: teamView, Tab: new QueryTab(
                "Query 1",
                new FakeSession(),
                view,
                new FakeResults(),
                DataModel.Relational,
                () => new AppSettings(),
                files: teamView,
                teamQuery: origin,
                teams: _teams.Library,
                teamView: teamView));
        }).ToList();
        _teams.Calls.SaveDoes = edited => _teams.Calls.Teams =
        [
            _teams.Calls.Teams[0] with
            {
                Items =
                [
                    .. _teams.Calls.Teams[0].Items.Where(item => item.Id != edited.Id),
                    QueryMoveFixture.Query(edited.Id, edited.Name, edited.Query),
                ],
            },
        ];

        var saved = await Task.WhenAll(tabs.Select(each => each.Tab.SaveAsync()));

        Assert.Equal([true, false, true], saved);
        Assert.Equal(["Q-1", "Q-3"], _teams.Calls.Saved.Select(save => save.Edited.Id));
        Assert.Equal([false, true, false], tabs.Select(each => each.Tab.IsDirty));
        Assert.Equal<(string, string)>([(TeamLibraryModel.ItemGone, "SELECT Q-2")], tabs[1].TeamView.Failures);
        Assert.Equal("SELECT Q-2", tabs[1].View.WholeText);
    }

    [Fact]
    public async Task ACopyInMyQueriesOfATextTheTeamRefusedLeavesTheTabWithTheTeam()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Refused, "too_large");
        _teamView.Keeps = true;

        Assert.False(await tab.SaveAsync());

        Assert.NotNull(tab.TeamQuery);
        Assert.True(tab.IsDirty);
    }

    // The team deleted it and nothing else has it, so the person is asked, and the text stays until they answer.
    [Fact]
    public async Task AChangeOfAQueryATeammateDeletedAsksInTheConflictSheet()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited =>
        {
            LibraryShows(edited.Query, UnsentTeamEditState.Conflict);
            _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, [])];
        };

        Assert.False(await tab.SaveAsync());

        Assert.Equal(1, _teamView.ConflictsShown);
        Assert.Empty(_teamView.Failures);
        Assert.True(tab.IsDirty);
        Assert.Equal("SELECT 33", _view.WholeText);
    }

    // Keep Mine puts the query back under its id, or beside one that moved away under a new id. The core doesn't say which
    // query that is, so the tab keeps its text and stays with the one it had.
    [Theory]
    [InlineData("Q-3", true)]
    [InlineData("Q-9", false)]
    public async Task KeepMineOverADeletionSavesTheTabOnlyWhereTheQueryKeepsItsId(string id, bool saves)
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited =>
        {
            LibraryShows(edited.Query, UnsentTeamEditState.Conflict);
            _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, [])];
        };
        _teamView.Resolves = async () =>
        {
            _teams.Calls.Unsent.Clear();
            _teams.Calls.Teams =
                [QueryMoveFixture.Team(QueryMoveFixture.Acme, [QueryMoveFixture.Query(id, "Loose", "SELECT 33")])];
            await _teams.Library.RefreshAsync();
        };

        Assert.Equal(saves, await tab.SaveAsync());

        Assert.Equal(!saves, tab.IsDirty);
        Assert.Equal("SELECT 33", _view.WholeText);
        _teams.Calls.Gone.Add("Q-3");
        await tab.SaveAsync();
        Assert.Equal(saves ? 0 : 1, _teamView.Failures.Count);
        Assert.Equal("Q-3", tab.TeamQuery?.Id);
    }

    // The text was kept once, so a second Save has nothing left and asks for no file.
    [Fact]
    public async Task ASecondSaveOfAGoneQueryKeptAsANewOneAsksForNoFile()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.Gone.Add("Q-3");
        var asked = new TaskCompletionSource();
        _teamView.Keeping = () => asked.Task;
        _teamView.Keeps = true;

        var first = tab.SaveAsync();
        var second = tab.SaveAsync();
        asked.SetResult();

        Assert.True(await first);
        Assert.True(await second);
        Assert.Equal(0, _teamView.PathsAsked);
        Assert.Single(_teamView.Failures);
    }

    // Nobody has read the teammate's text yet, so the save after it has to meet it as a conflict.
    [Theory]
    [InlineData(UnsentTeamEditState.Conflict)]
    [InlineData(UnsentTeamEditState.Refused)]
    public async Task ATeammatesTextBehindADiscardedEditIsNoStartForTheNextSave(UnsentTeamEditState held)
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, held, "too_large");
        Assert.False(await tab.SaveAsync());

        LibraryShows("SELECT theirs");
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();
        Assert.Equal("SELECT 33", _view.WholeText);
        Assert.True(tab.IsDirty);
        await tab.SaveAsync();

        Assert.Equal("SELECT 3", _teams.Calls.Saved[^1].Opened.Query);
    }

    [Fact]
    public async Task ASignInClosedDuringASaveSaysNothingAndLeavesTheTabUnsaved()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.Fails["save"] = KeyErrors.Cancelled;

        Assert.False(await tab.SaveAsync());

        Assert.Empty(_teamView.Failures);
        Assert.True(tab.IsDirty);
    }

    [Fact]
    public async Task AfterASaveWhoseEndCannotBeReadTheDialogStartsFromItsOwnText()
    {
        await _teams.Library.RefreshAsync();
        var draft = new TeamQueryDraft(_teams.Library, _teams.Library.Query(QueryMoveFixture.Acme, "Q-3")!);
        _teams.Calls.SaveDoes = edited =>
        {
            LibraryShows(edited.Query, name: edited.Name);
            _teams.Calls.Fails["unsent"] = SyncErrors.Of("sync.storage");
        };

        Assert.Equal(
            new TeamSaveOutcome.Failed("sync.storage"),
            await draft.SaveAsync(() => draft.Opened with { Name = "Mine", Query = "SELECT 33" }));
        _teams.Calls.Fails.Remove("unsent");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, name: edited.Name);
        Assert.Equal(
            new TeamSaveOutcome.Saved(),
            await draft.SaveAsync(() => draft.Opened with { Name = "Mine", Query = "SELECT 333" }));

        Assert.Equal(
            [("Loose", "SELECT 3"), ("Mine", "SELECT 33")],
            _teams.Calls.Saved.Select(save => (save.Opened.Name, save.Opened.Query)));
    }

    [Fact]
    public async Task AFieldLeftAloneInTheDialogTakesWhatARefusedSaveLeftInTheLibrary()
    {
        await _teams.Library.RefreshAsync();
        var draft = new TeamQueryDraft(_teams.Library, _teams.Library.Query(QueryMoveFixture.Acme, "Q-3")!);
        LibraryShows("SELECT 33", UnsentTeamEditState.Refused, "too_large", name: "Renamed");
        await _teams.Library.RefreshAsync();

        await draft.SaveAsync(() => draft.Opened with { Keyword = "loose" });

        var (opened, edited) = Assert.Single(_teams.Calls.Saved);
        Assert.Equal(("Renamed", "SELECT 33"), (opened.Name, opened.Query));
        Assert.Equal(("Renamed", "SELECT 33", "loose"), (edited.Name, edited.Query, edited.Keyword));
    }

    // The first save sent another name, so the old one is a change by now.
    [Fact]
    public async Task ANameChangedBackAfterARefusalIsSentAsAChange()
    {
        await _teams.Library.RefreshAsync();
        var draft = new TeamQueryDraft(_teams.Library, _teams.Library.Query(QueryMoveFixture.Acme, "Q-3")!);
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Refused, "too_large", edited.Name);
        await draft.SaveAsync(() => draft.Opened with { Name = "Mine", Query = "SELECT 33" });

        await draft.SaveAsync(() => draft.Opened with { Query = "SELECT 333" });

        var (opened, edited) = _teams.Calls.Saved[^1];
        Assert.Equal(("Mine", "Loose"), (opened.Name, edited.Name));
    }

    [Fact]
    public async Task ASaveThatWaitsIsSentOnceTheLibraryListsItNoLonger()
    {
        LibraryShows("SELECT 33", UnsentTeamEditState.Pending);
        await _teams.Library.RefreshAsync();
        Assert.False(_teams.Library.IsSent(QueryMoveFixture.Acme, "q-3"));

        LibraryShows("SELECT 33");
        _teams.Calls.Fails["unsent"] = SyncErrors.Of("sync.storage");
        await _teams.Library.RefreshAsync();
        Assert.False(_teams.Library.IsSent(QueryMoveFixture.Acme, "q-3"));

        _teams.Calls.Fails.Remove("unsent");
        await _teams.Library.RefreshAsync();
        Assert.True(_teams.Library.IsSent(QueryMoveFixture.Acme, "q-3"));
    }

    [Fact]
    public async Task OneSaveRunsAtATime()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        var open = new TaskCompletionSource();
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query, UnsentTeamEditState.Conflict);
        _teamView.Resolves = () => open.Task;

        var first = tab.SaveAsync();
        var second = tab.SaveAsync();
        Assert.Single(_teams.Calls.Saved);
        // A read of the library meanwhile leaves the text alone.
        LibraryShows("SELECT 0");
        tab.FollowTeamQuery();
        Assert.Equal("SELECT 33", _view.WholeText);
        open.SetResult();

        await Task.WhenAll(first, second);
        Assert.Equal(2, _teams.Calls.Saved.Count);
    }

    [Theory]
    [InlineData("viewer", TeamLibraryModel.NotWritable)]
    [InlineData("no seat", TeamProblems.SeatRequired)]
    [InlineData("signed out", "sync.signed_out")]
    [InlineData("plan ended", TeamLibraryModel.PullOnly)]
    [InlineData("not read", TeamLibraryModel.NotPulled)]
    [InlineData("another account", TeamLibraryModel.UnknownTeam)]
    public async Task EachReasonATeamTakesNoChangeHasItsOwnCode(string reason, string code)
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        switch (reason)
        {
            case "viewer":
                _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, role: TeamRole.Member)];
                break;
            case "no seat":
                _teams.Calls.Statuses =
                    [new TeamScopeStatus(QueryMoveFixture.Acme, null, false, false, TeamProblems.SeatRequired)];
                break;
            case "signed out":
                _teams.Session = null;
                break;
            case "plan ended":
                _teams.Calls.Statuses = [new TeamScopeStatus(QueryMoveFixture.Acme, null, true, false, null)];
                break;
            case "not read":
                _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, role: null)];
                break;
            default:
                _teams.Calls.Teams = [];
                break;
        }

        await _teams.Library.RefreshAsync();

        Assert.False(await tab.SaveAsync());
        Assert.Equal<(string, string)>([(code, "SELECT 33")], _teamView.Failures);
        Assert.Empty(_teams.Calls.Saved);
    }

    [Fact]
    public async Task ATeamThatTakesChangesAgainIsReadBeforeTheSaveIsRefused()
    {
        _teams.Calls.Statuses = [new TeamScopeStatus(QueryMoveFixture.Acme, null, true, false, null)];
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");
        _teams.Calls.Statuses = [];
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query);

        Assert.True(await tab.SaveAsync());
    }

    [Fact]
    public async Task ClosingAsksAboutATeamQuerysChangesAsForAFile()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Assert.True(await tab.ConfirmCloseAsync(offerSave: true));
        Assert.Equal(0, _teamView.ClosesAsked);

        Type(tab, "SELECT 33");
        _teams.Calls.SaveDoes = edited => LibraryShows(edited.Query);
        Assert.True(await tab.ConfirmCloseAsync(offerSave: true));

        Assert.Equal(1, _teamView.ClosesAsked);
        Assert.Single(_teams.Calls.Saved);
    }

    [Fact]
    public async Task ASessionKeepsTheTeamQueryAndWhatIsUnsavedInIt()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Type(tab, "SELECT 33");

        var kept = tab.WithPendingWork(tab.Snapshot());
        var folder = Directory.CreateTempSubdirectory("tablepro-teamquery-");
        SessionTab read;
        try
        {
            var store = new SessionStore(Path.Combine(folder.FullName, "session.json"));
            store.Save(new SessionState
            {
                Connections = [new SessionConnection { ConnectionId = Guid.NewGuid(), EngineId = "sqlite", Tabs = [kept] }],
            });
            read = Assert.Single(Assert.Single(store.Load().Connections).Tabs);
        }
        finally
        {
            folder.Delete(recursive: true);
        }

        Assert.True(read.HasRecoveredWork);
        Assert.Equal(("SELECT 33", "SELECT 3"), (read.Sql, read.TeamQuery?.Query));
        var restored = Tab(read.TeamQuery, read.Sql);
        Assert.True(restored.IsDirty);
        Assert.Equal("Loose", restored.Title);
    }

    [Fact]
    public async Task ALineBreakOfTwoCharactersIsNoChange()
    {
        LibraryShows("SELECT 3\r\nFROM t");
        await _teams.Library.RefreshAsync();

        var tab = Tab(text: "SELECT 3\nFROM t");
        tab.FollowTeamQuery();

        Assert.False(tab.IsDirty);
    }

    private sealed class FakeTeamView(FakeQueryView view) : IQueryFileView, ITeamQueryView
    {
        public int ClosesAsked { get; private set; }

        public int ConflictsShown { get; private set; }

        public List<string?> Waits { get; } = [];

        public List<(string Code, string Text)> Failures { get; } = [];

        public Func<Task>? Resolves { get; set; }

        public Task ResolveTeamConflictsAsync()
        {
            ConflictsShown++;
            return Resolves?.Invoke() ?? Task.CompletedTask;
        }

        // Whether the person keeps the text in My Queries, which they answer once Keeping lets them.
        public bool Keeps { get; set; }

        public Func<Task>? Keeping { get; set; }

        public async Task<bool> ShowTeamSaveFailedAsync(string name, string code, Func<string> text)
        {
            if (Keeping is { } keeping)
            {
                await keeping();
            }

            Failures.Add((code, text()));
            return Keeps;
        }

        public void ShowTeamSaveWaits(string? code) => Waits.Add(code);

        public void ReplaceText(string text) => view.WholeText = text;

        public int PathsAsked { get; private set; }

        public Task<string?> PickSavePathAsync(string suggestedName, string? folder)
        {
            PathsAsked++;
            return Task.FromResult<string?>(null);
        }

        public Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave)
        {
            ClosesAsked++;
            return Task.FromResult(SaveBeforeClose.Save);
        }

        public Task<SaveOverChange> AskSaveOverChangeAsync(string path) => Task.FromResult(SaveOverChange.Cancel);

        public void ShowDiskChange(DiskChange change)
        {
        }

        public Task ShowSaveFailedAsync(string path, Exception failure) => Task.CompletedTask;

        public Task ShowReloadFailedAsync(string path, Exception failure) => Task.CompletedTask;
    }
}
