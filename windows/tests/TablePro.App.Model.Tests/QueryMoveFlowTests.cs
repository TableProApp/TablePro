using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryMoveFlowTests
{
    private readonly QueryMoveFixture _teams = new();
    private readonly FakeMoveView _view = new();
    private readonly QueryMoveFlow _flow;
    private SavedQueryContents _mine = new([], []);

    public QueryMoveFlowTests() => _flow = new QueryMoveFlow(
        _teams.Library,
        _view,
        QueryMoveFixture.Connection,
        () => Task.FromResult(_mine));

    private QueryMoveRequest Out(params string[] ids) =>
        _teams.Library.MoveRules.Request(_teams.Selection(ids), QueryPlace.MyQueries)!;

    private IEnumerable<string> Moves => _teams.Calls.Calls.Where(call => call.StartsWith("move ", StringComparison.Ordinal));

    [Fact]
    public async Task AMoveAsksOnceAndUndoPutsEachItemBackWhereItWas()
    {
        await _teams.Library.RefreshAsync();

        Assert.True(await _flow.MoveAsync(Out("Q-1", "Q-3")));
        Assert.Equal(QueryPlace.MyQueries, _flow.Undoable);
        Assert.True(await _flow.UndoAsync());
        Assert.Null(_flow.Undoable);
        Assert.True(await _flow.RedoAsync());

        Assert.Equal(
            [
                "move Q-1,Q-3 team_acme to mine/",
                "move Q-1 mine to team_acme/F-1",
                "move Q-3 mine to team_acme/",
                "move Q-1,Q-3 team_acme to mine/",
            ],
            Moves);
        Assert.Single(_view.Asked);
        Assert.Equal(QueryPlace.MyQueries, _flow.Undoable);
        Assert.Null(_flow.Redoable);
    }

    [Fact]
    public async Task AFolderCountsWhatItBringsAtAnyDepth()
    {
        await _teams.Library.RefreshAsync();

        await _flow.MoveAsync(Out("F-1"));

        var item = Assert.Single(Assert.Single(_view.Asked).Request.Items);
        Assert.Equal(2, item.QueryCount);
        Assert.Equal([QueryMoveFixture.Connection.ToString()], item.ConnectionIds);
    }

    [Fact]
    public async Task AFolderOfMineCountsTheQueriesOfOtherConnectionsToo()
    {
        await _teams.Library.RefreshAsync();
        var folder = Guid.NewGuid();
        _mine = new SavedQueryContents(
            [new StoredSavedQuery(Guid.NewGuid(), "Elsewhere", "x", null, Guid.NewGuid(), folder, 0)],
            [new StoredSavedQueryFolder(folder, "Reports", null, null, 0)]);
        var row = _teams.Row(folder.ToString(), new SavedQueryList([], [new SavedQueryFolder(folder, "Reports", null, 0)]));

        await _flow.MoveAsync(_teams.Library.MoveRules.Request(QueryMoveSelection.Of([row]), QueryMoveFixture.AcmePlace)!);

        Assert.Equal(1, Assert.Single(Assert.Single(_view.Asked).Request.Items).QueryCount);
    }

    [Fact]
    public async Task NoToTheQuestionMovesNothing()
    {
        await _teams.Library.RefreshAsync();
        _view.Confirms = false;

        Assert.False(await _flow.MoveAsync(Out("Q-3")));

        Assert.Empty(Moves);
        Assert.Null(_flow.Undoable);
    }

    [Fact]
    public async Task WhatWasRefusedIsNamedAndNotUndone()
    {
        await _teams.Library.RefreshAsync();
        _teams.Calls.Moved = new(
            1,
            0,
            [new RefusedQueryMove(new TeamItemRef(TeamItemKind.Query, "q-1"), "sync.team_library.item_gone")],
            [],
            null);

        await _flow.MoveAsync(Out("Q-1", "Q-3"));
        _teams.Calls.Moved = new(1, 0, [], [], null);
        await _flow.UndoAsync();

        var (names, count, codes) = Assert.Single(_view.Refused);
        Assert.Equal(["Revenue"], names);
        Assert.Equal(1, count);
        Assert.Equal(["sync.team_library.item_gone"], codes);
        Assert.Equal("move Q-3 mine to team_acme/", Moves.Last());
    }

    // The core also refuses single items inside a folder, whose id the request doesn't have.
    [Fact]
    public async Task ItemsRefusedInsideAFolderAreCountedAndNamedWhereTheirNameIsKnown()
    {
        await _teams.Library.RefreshAsync();
        _teams.Calls.Moved = new(
            1,
            0,
            [
                new RefusedQueryMove(new TeamItemRef(TeamItemKind.Query, "q-1"), TeamLibraryModel.InConflict),
                new RefusedQueryMove(new TeamItemRef(TeamItemKind.Query, "q-9"), TeamLibraryModel.InConflict),
            ],
            [],
            null);

        Assert.True(await _flow.MoveAsync(Out("F-1")));

        var (names, count, codes) = Assert.Single(_view.Refused);
        Assert.Equal(["Revenue"], names);
        Assert.Equal(2, count);
        Assert.Equal([TeamLibraryModel.InConflict], codes);
    }

    [Fact]
    public async Task AnUndoThatFailedIsTheNextOneAgain()
    {
        await _teams.Library.RefreshAsync();
        await _flow.MoveAsync(Out("Q-1"));
        await _flow.MoveAsync(Out("Q-3"));
        _teams.Calls.Fails["move"] = SyncErrors.Of("sync.network");

        Assert.False(await _flow.UndoAsync());
        _teams.Calls.Fails.Remove("move");
        Assert.Null(_flow.Redoable);
        Assert.True(await _flow.UndoAsync());

        Assert.Equal("move Q-3 mine to team_acme/", Moves.Last());
        Assert.Equal(QueryPlace.MyQueries, _flow.Undoable);
    }

    [Fact]
    public async Task OfAnUndoOnlyWhatStayedIsTakenBackNextAndNothingThatIsGone()
    {
        await _teams.Library.RefreshAsync();
        await _flow.MoveAsync(Out("Q-3"));
        _teams.Calls.Moved = new(
            0,
            0,
            [new RefusedQueryMove(new TeamItemRef(TeamItemKind.Query, "Q-3"), "sync.locked")],
            [],
            null);
        Assert.False(await _flow.UndoAsync());
        Assert.Equal(QueryPlace.MyQueries, _flow.Undoable);

        _teams.Calls.Moved = new(
            0,
            0,
            [new RefusedQueryMove(new TeamItemRef(TeamItemKind.Query, "Q-3"), TeamLibraryModel.ItemGone)],
            [],
            null);
        Assert.False(await _flow.UndoAsync());

        Assert.Null(_flow.Undoable);
        Assert.Null(_flow.Redoable);
    }

    [Fact]
    public async Task AnUndoIntoAFolderDeletedMeanwhileGoesToTheTopLevel()
    {
        await _teams.Library.RefreshAsync();
        await _flow.MoveAsync(Out("Q-1"));
        _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, []), QueryMoveFixture.Team(QueryMoveFixture.Beta, [])];
        await _teams.Library.RefreshAsync();

        Assert.True(await _flow.UndoAsync());

        Assert.Equal("move Q-1 mine to team_acme/", Moves.Last());
    }

    [Fact]
    public async Task AnUndoIntoMyFolderDeletedMeanwhileGoesToTheTopLevel()
    {
        await _teams.Library.RefreshAsync();
        var folder = Guid.NewGuid();
        var query = Guid.NewGuid();
        var row = _teams.Row(query.ToString(), new SavedQueryList(
            [new SavedQuery(query, "Mine", "x", null, folder, 0, DateTimeOffset.UnixEpoch)],
            [new SavedQueryFolder(folder, "Reports", null, 0)]));
        await _flow.MoveAsync(_teams.Library.MoveRules.Request(QueryMoveSelection.Of([row]), QueryMoveFixture.AcmePlace)!);

        await _flow.UndoAsync();

        Assert.EndsWith(" team_acme to mine/", Moves.Last());
    }

    // The list leaves out other connections' queries, so a full folder can still hold more.
    [Fact]
    public async Task AFolderCheckedOnlyThroughItsQueriesMovesThemWhenItHoldsMore()
    {
        await _teams.Library.RefreshAsync();
        var folder = Guid.NewGuid();
        var query = Guid.NewGuid();
        var row = _teams.Row(folder.ToString(), new SavedQueryList(
            [new SavedQuery(query, "Mine", "x", null, folder, 0, DateTimeOffset.UnixEpoch)],
            [new SavedQueryFolder(folder, "Reports", null, 0)]));
        var stored = new StoredSavedQuery(query, "Mine", "x", null, null, folder, 0);
        var alone = new SavedQueryContents([stored], [new StoredSavedQueryFolder(folder, "Reports", null, null, 0)]);
        var more = alone with { Queries = [stored, stored with { Id = Guid.NewGuid(), ConnectionId = Guid.NewGuid() }] };
        var child = Assert.Single(row.Children);
        var checks = new QueryChecks();
        async Task<string> MovedAsync(SavedQueryContents mine)
        {
            _mine = mine;
            await _flow.MoveAsync(
                _teams.Library.MoveRules.Request(QueryMoveSelection.Of([row, child], checks), QueryMoveFixture.AcmePlace)!);
            return Assert.Single(_view.Asked[^1].Request.Items).Item.Id;
        }

        // Its one query is checked, and the folder follows.
        checks.Change([child, row], []);
        Assert.Equal(query.ToString().ToUpperInvariant(), await MovedAsync(more));
        Assert.Equal(folder.ToString().ToUpperInvariant(), await MovedAsync(alone));

        // The folder itself is checked, and its query follows.
        checks.Change([], [child, row]);
        checks.Change([row, child], []);
        Assert.Equal(folder.ToString().ToUpperInvariant(), await MovedAsync(more));
    }

    [Fact]
    public async Task NotMovedYetEndsOnceTheItemArrived()
    {
        await _teams.Library.RefreshAsync();
        _teams.Calls.Moved = new(0, 1, [], [], "sync.network");
        await _flow.MoveAsync(Out("Q-3"));
        var notice = _view.Notice;
        Assert.Equal(QueryMoveNoticeKind.Waits, notice?.Kind);
        // Not listed yet, and the team still has it.
        Assert.Same(notice, _teams.Library.Still(notice));

        _teams.Calls.Moves.Add(QueryMoveFixture.Move(new QueryMoveState.Waiting()));
        await _teams.Library.RefreshAsync();
        Assert.Same(notice, _teams.Library.Still(notice));

        _teams.Calls.Moves.Clear();
        _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, [])];
        await _teams.Library.RefreshAsync();
        Assert.Null(_teams.Library.Still(notice));

        var kept = new QueryMoveNotice(QueryMoveNoticeKind.KeptBoth);
        Assert.Same(kept, _teams.Library.Still(kept));
    }

    [Fact]
    public async Task ACanceledMoveTakesItsNoticeAlong()
    {
        var move = QueryMoveFixture.Move(new QueryMoveState.Waiting());
        _teams.Calls.Moved = new(0, 1, [], [], "sync.network");
        await _teams.Library.RefreshAsync();
        await _flow.MoveAsync(Out("Q-3"));
        Assert.NotNull(_view.Notice);

        await _flow.CancelAsync(move);

        Assert.Null(_view.Notice);
    }

    [Fact]
    public async Task AnAnswerACancelOrACopyThatFailedSaysWhichMoveAndWhy()
    {
        var move = QueryMoveFixture.Move(QueryMoveFixture.TwoVersions);
        _teams.Calls.Moves.Add(move);
        await _teams.Library.RefreshAsync();

        _teams.Calls.Fails["answer"] = SyncErrors.Of("sync.network");
        Assert.True(await _flow.AnswerAsync(move, QueryMoveFixture.TwoVersions, QueryMoveKeep.Source));
        _teams.Calls.Fails["copy"] = SyncErrors.Of("sync.locked");
        await _flow.CopyToMyQueriesAsync(_teams.Selection("Q-1"));

        Assert.Equal<(QueryMoveStatus?, string)>([(move, "sync.network"), (null, "sync.locked")], _view.Failed);
    }

    [Fact]
    public async Task AMoveThatFailedWholeSaysWhyAndLeavesNoUndo()
    {
        await _teams.Library.RefreshAsync();
        _teams.Calls.Fails["move"] = SyncErrors.Of("sync.locked");

        Assert.False(await _flow.MoveAsync(Out("Q-3")));

        Assert.Equal(["sync.locked"], Assert.Single(_view.Refused).Codes);
        Assert.Null(_flow.Undoable);
        Assert.Null(_teams.Row("Q-3").Mark);
    }

    [Theory]
    [InlineData(0, false, QueryMoveNoticeKind.MovedElsewhere)]
    [InlineData(1, false, QueryMoveNoticeKind.Waits)]
    [InlineData(0, true, QueryMoveNoticeKind.KeptBoth)]
    public async Task MovedElsewhereShowsOnlyWhenNothingWaitsAndNothingWasKeptInBothPlaces(
        int waiting,
        bool keptBoth,
        QueryMoveNoticeKind shown)
    {
        _teams.Calls.Teams =
        [
            QueryMoveFixture.Team(
                QueryMoveFixture.Acme,
                [
                    QueryMoveFixture.Query("Q-1", "Other", "x", connection: Guid.NewGuid().ToString()),
                    QueryMoveFixture.Query("Q-2", "Other", "x", connection: Guid.NewGuid().ToString()),
                ]),
        ];
        await _teams.Library.RefreshAsync();
        _teams.Calls.Moved = new(
            1,
            waiting,
            [],
            keptBoth ? [new TeamItemRef(TeamItemKind.Query, "Q-2")] : [],
            waiting > 0 ? "sync.network" : null);

        await _flow.MoveAsync(Out("Q-1", "Q-2"));

        Assert.Equal(shown, _view.Notice?.Kind);
    }

    [Fact]
    public async Task AMoveThatEndsWellSaysNothing()
    {
        await _teams.Library.RefreshAsync();

        await _flow.MoveAsync(Out("Q-1", "Q-3"));

        Assert.Null(_view.Notice);
        Assert.Empty(_view.Refused);
    }

    [Fact]
    public async Task ACopyOfAnotherConnectionsQuerySaysWhereItWent()
    {
        await _teams.Library.RefreshAsync();
        await _flow.CopyToMyQueriesAsync(_teams.Selection("Q-1"));
        Assert.Null(_view.Notice);

        _teams.Calls.Teams =
        [
            QueryMoveFixture.Team(
                QueryMoveFixture.Acme,
                [QueryMoveFixture.Query("Q-1", "Other", "x", connection: Guid.NewGuid().ToString())]),
        ];
        await _teams.Library.RefreshAsync();
        await _flow.CopyToMyQueriesAsync(_teams.Selection("Q-1"));

        Assert.Equal(QueryMoveNoticeKind.CopiedElsewhere, _view.Notice?.Kind);
        Assert.Contains("copy team_acme Q-1", _teams.Calls.Calls);
    }

    [Fact]
    public async Task ACanceledMoveStillBlockedIsStoppedNext()
    {
        var move = QueryMoveFixture.Move(new QueryMoveState.Blocked("sync.locked"));
        _teams.Calls.Moves.Add(move);
        await _teams.Library.RefreshAsync();

        await _flow.ShowStatusAsync(move);
        await _flow.ShowStatusAsync(move);

        Assert.Equal([false, true], _view.Stops);
        Assert.Contains("answer Q-3 unseen Source", _teams.Calls.Calls);
        Assert.Contains("dismiss move Q-3", _teams.Calls.Calls);
    }

    [Fact]
    public async Task ACancelThatFailedOrANewMoveOfTheItemStartsOverWithCancel()
    {
        var move = QueryMoveFixture.Move(new QueryMoveState.Blocked("sync.locked"));
        _teams.Calls.Moves.Add(move);
        await _teams.Library.RefreshAsync();

        _teams.Calls.Fails["answer"] = SyncErrors.Of("sync.network");
        await _flow.ShowStatusAsync(move);
        _teams.Calls.Fails.Remove("answer");
        await _flow.ShowStatusAsync(move);
        _teams.Calls.Moves.Clear();
        await _teams.Library.RefreshAsync();
        await _flow.MoveAsync(Out("Q-3"));
        _teams.Calls.Moves.Add(move);
        await _teams.Library.RefreshAsync();
        await _flow.ShowStatusAsync(move);

        Assert.Equal([false, false, false], _view.Stops);
    }

    [Fact]
    public async Task ARefusedMoveIsClearedOnceItWasRead()
    {
        var move = QueryMoveFixture.Move(new QueryMoveState.Refused("role", false));
        _teams.Calls.Moves.Add(move);
        await _teams.Library.RefreshAsync();

        await _flow.ShowStatusAsync(move);

        Assert.Equal(1, _view.Told);
        Assert.Empty(_teams.Library.Moves.Moves);
    }

    [Fact]
    public async Task AVersionThatJustChangedIsShownAgain()
    {
        var move = QueryMoveFixture.Move(QueryMoveFixture.TwoVersions);
        _teams.Calls.Moves.Add(move);
        await _teams.Library.RefreshAsync();
        _teams.Calls.Fails["answer"] = SyncErrors.Of("sync.changed");

        Assert.False(await _flow.AnswerAsync(move, QueryMoveFixture.TwoVersions, QueryMoveKeep.Target));
        _teams.Calls.AnswerKeepsBoth = true;
        Assert.True(await _flow.AnswerAsync(move, QueryMoveFixture.TwoVersions, QueryMoveKeep.Source));

        Assert.Equal(QueryMoveNoticeKind.KeptBoth, _view.Notice?.Kind);
        Assert.Contains("answer Q-3 s Source", _teams.Calls.Calls);
    }

    [Fact]
    public async Task ASignInThatEndedTakesItsUndoAlong()
    {
        await _teams.Library.RefreshAsync();
        await _flow.MoveAsync(Out("Q-3"));

        _teams.Session = "session-2";
        await _teams.Library.RefreshAsync();

        Assert.Null(_flow.Undoable);
        Assert.False(await _flow.UndoAsync());
    }

    [Fact]
    public async Task TheFirstMoveIntoATeamWithNoKeyMakesItsKeyAndSaysSo()
    {
        _teams.Calls.Teams =
        [
            QueryMoveFixture.Team(QueryMoveFixture.Acme, role: TeamRole.Owner, access: TeamAccess.NoTeamKey),
            QueryMoveFixture.Team(QueryMoveFixture.Beta),
        ];
        await _teams.Library.RefreshAsync();
        var row = _teams.Rows()[2].Children.First(each => each.Id == "Q-3");

        await _flow.MoveAsync(_teams.Library.MoveRules.Request(QueryMoveSelection.Of([row]), QueryMoveFixture.AcmePlace)!);

        Assert.True(Assert.Single(_view.Asked).CreatesKeys);
        Assert.Contains("create team_acme", _teams.Calls.Calls);
    }

    private sealed class FakeMoveView : IQueryMoveView
    {
        public bool Confirms { get; set; } = true;

        public List<(QueryMoveRequest Request, bool CreatesKeys)> Asked { get; } = [];

        public List<(IReadOnlyList<string> Names, int Count, IReadOnlyList<string> Codes)> Refused { get; } = [];

        public List<(QueryMoveStatus? Move, string Code)> Failed { get; } = [];

        public List<bool> Stops { get; } = [];

        public int Told { get; private set; }

        public QueryMoveNotice? Notice { get; private set; }

        public Task<bool> ConfirmMoveAsync(QueryMoveRequest request, bool createsKeys)
        {
            Asked.Add((request, createsKeys));
            return Task.FromResult(Confirms);
        }

        public Task ShowRefusedAsync(IReadOnlyList<string> names, int count, IReadOnlyList<string> codes)
        {
            Refused.Add((names, count, codes));
            return Task.CompletedTask;
        }

        public Task ShowFailedAsync(QueryMoveStatus? move, string code)
        {
            Failed.Add((move, code));
            return Task.CompletedTask;
        }

        public void ShowNotice(QueryMoveNotice? notice) => Notice = notice;

        public Task ShowStatusAsync(QueryMoveStatus move)
        {
            Told++;
            return Task.CompletedTask;
        }

        public Task<bool> AskCancelAsync(QueryMoveStatus move, bool stops)
        {
            Stops.Add(stops);
            return Task.FromResult(true);
        }
    }
}
