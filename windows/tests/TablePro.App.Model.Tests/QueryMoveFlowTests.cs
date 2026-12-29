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

        var (refused, codes) = Assert.Single(_view.Refused);
        Assert.Equal(["Q-1"], refused);
        Assert.Equal(["sync.team_library.item_gone"], codes);
        Assert.Equal("move Q-3 mine to team_acme/", Moves.Last());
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

        public List<(string[] Items, IReadOnlyList<string> Codes)> Refused { get; } = [];

        public List<bool> Stops { get; } = [];

        public int Told { get; private set; }

        public QueryMoveNotice? Notice { get; private set; }

        public Task<bool> ConfirmMoveAsync(QueryMoveRequest request, bool createsKeys)
        {
            Asked.Add((request, createsKeys));
            return Task.FromResult(Confirms);
        }

        public Task ShowRefusedAsync(QueryMoveRequest request, IReadOnlyList<QueryMoveItem> refused, IReadOnlyList<string> codes)
        {
            Refused.Add(([.. refused.Select(item => item.Item.Id)], codes));
            return Task.CompletedTask;
        }

        public Task ShowFailedAsync(QueryMoveStatus? move, string code) => Task.CompletedTask;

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
