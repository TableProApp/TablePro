using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryMoveRulesTests
{
    private readonly QueryMoveFixture _teams = new();

    private static SavedQuery Mine(Guid id, string name, Guid? folder = null) =>
        new(id, name, "SELECT 9", null, folder, 0, DateTimeOffset.UnixEpoch);

    [Fact]
    public async Task ATeamsFoldersAreRowsWithWhatTheyHoldInside()
    {
        await _teams.Library.RefreshAsync();

        var rows = _teams.Rows();

        Assert.Equal([null, QueryMoveFixture.Acme, QueryMoveFixture.Beta], rows.Select(row => row.Place.TeamId));
        Assert.All(rows, row => Assert.Equal(QueryRowKind.Section, row.Kind));
        Assert.Equal(["Reports", "Loose"], rows[1].Children.Select(row => row.Name));
        Assert.Equal(["Old", "Revenue"], rows[1].Children[0].Children.Select(row => row.Name));
        Assert.Empty(rows[2].Children);
    }

    [Fact]
    public async Task AFolderPickerListsATeamsFoldersByTheirPath()
    {
        await _teams.Library.RefreshAsync();

        var folders = QueryLibraryTree.Folders(_teams.Library.Team(QueryMoveFixture.Acme)!);

        Assert.Equal(
            [("F-1", "Reports", 0), ("F-2", "Reports / Old", 1)],
            folders.Select(folder => (folder.Id, folder.Choice.Path, folder.Choice.Depth)));
    }

    [Fact]
    public void WithNoTeamTheRowsAreThisPersonsOwnWithoutASection()
    {
        var row = Assert.Single(_teams.Rows(new SavedQueryList([Mine(Guid.NewGuid(), "Top")], [])));

        Assert.Equal((QueryRowKind.Query, "Top"), (row.Kind, row.Name));
    }

    [Fact]
    public async Task AFolderWhoseParentsLeadBackToItShowsAtTheTopLevel()
    {
        _teams.Calls.Teams =
        [
            QueryMoveFixture.Team(
                QueryMoveFixture.Acme,
                [
                    QueryMoveFixture.Folder("A", "A", "B"),
                    QueryMoveFixture.Folder("B", "B", "A"),
                    QueryMoveFixture.Folder("C", "C", "gone"),
                ]),
        ];
        await _teams.Library.RefreshAsync();

        Assert.Equal(["A", "B", "C"], _teams.Rows()[1].Children.Select(row => row.Name));
    }

    [Fact]
    public async Task AMoveThatWaitsShowsOnlyInTheNewPlaceAndABlockedOneInBoth()
    {
        var id = Guid.NewGuid();
        var mine = new SavedQueryList([Mine(id, "Loose")], []);
        _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, [QueryMoveFixture.Query(id.ToString().ToUpperInvariant(), "Loose", "x")])];
        _teams.Calls.Moves.Add(QueryMoveFixture.Move(new QueryMoveState.Waiting(), id.ToString()));
        await _teams.Library.RefreshAsync();

        var waiting = _teams.Rows(mine);
        _teams.Calls.Moves[0] = _teams.Calls.Moves[0] with { State = new QueryMoveState.Blocked("sync.locked") };
        await _teams.Library.RefreshAsync();
        var blocked = _teams.Rows(mine);

        Assert.Equal(QueryMoveMark.Moving, Assert.Single(waiting[0].Children).Mark);
        Assert.Empty(waiting[1].Children);
        Assert.Equal(QueryMoveMark.Paused, Assert.Single(blocked[0].Children).Mark);
        Assert.Equal(QueryMoveMark.Paused, Assert.Single(blocked[1].Children).Mark);
    }

    [Fact]
    public async Task AFolderOnItsWayOutStaysWhileAQueryInItDoes()
    {
        _teams.Calls.Teams =
        [
            QueryMoveFixture.Team(
                QueryMoveFixture.Acme,
                [QueryMoveFixture.Folder("F-1", "Reports"), QueryMoveFixture.Query("Q-1", "Revenue", "x", "F-1")]),
        ];
        var folder = QueryMoveFixture.Move(new QueryMoveState.Waiting()) with
        {
            Item = new TeamItemRef(TeamItemKind.Folder, "F-1"),
        };
        _teams.Calls.Moves.Add(folder);
        _teams.Calls.Moves.Add(QueryMoveFixture.Move(new QueryMoveState.Blocked("sync.locked"), "Q-1"));
        await _teams.Library.RefreshAsync();
        var paused = _teams.Rows()[1].Children;
        _teams.Calls.Moves[1] = QueryMoveFixture.Move(new QueryMoveState.Waiting(), "Q-1");
        await _teams.Library.RefreshAsync();

        var held = Assert.Single(paused);
        Assert.Equal(("F-1", QueryMoveMark.Moving), (held.Id, held.Mark!.Value));
        Assert.Equal(QueryMoveMark.Paused, Assert.Single(held.Children).Mark);
        Assert.Empty(_teams.Rows()[1].Children);
    }

    [Theory]
    [InlineData("waiting", false, true, QueryMoveMark.Moving)]
    [InlineData("blocked", false, true, QueryMoveMark.Paused)]
    [InlineData("differs", false, false, QueryMoveMark.TwoVersions)]
    [InlineData("refused", true, false, QueryMoveMark.NotMoved)]
    [InlineData("came back", true, false, QueryMoveMark.PutBack)]
    public void EachStateSaysWhatCanBeDoneWithIt(string name, bool movesAgain, bool cancels, QueryMoveMark mark)
    {
        QueryMoveState state = name switch
        {
            "waiting" => new QueryMoveState.Waiting(),
            "blocked" => new QueryMoveState.Blocked("sync.locked"),
            "differs" => QueryMoveFixture.TwoVersions,
            "refused" => new QueryMoveState.Refused("role", false),
            _ => new QueryMoveState.CameBack(),
        };
        var move = QueryMoveFixture.Move(state);
        var list = new QueryMoveList([move], new HashSet<(QueryItemKey, QueryPlace)>());
        var item = new QueryItemKey(TeamItemKind.Query, "q-3");

        Assert.Equal(movesAgain, list.CanMove(item, QueryMoveFixture.AcmePlace));
        Assert.Equal(cancels, move.CanCancel());
        Assert.Equal(mark, list.Mark(item, QueryPlace.MyQueries));
        Assert.Null(list.Mark(item, new QueryPlace(QueryMoveFixture.Beta)));
        // A move that lost its source has nothing to take back.
        Assert.False((move with { HasSource = false }).CanCancel());
        Assert.True((move with { HasSource = false }).NeedsPerson());
    }

    [Fact]
    public async Task AnItemInsideAPickedFolderGoesWithIt()
    {
        await _teams.Library.RefreshAsync();

        var picked = _teams.Selection("F-1", "Q-2", "Q-3");

        Assert.Equal(["F-1", "Q-3"], picked.Items.Select(item => item.Item.Id));
    }

    [Fact]
    public async Task RowsOfTwoPlacesAreNoSelection()
    {
        await _teams.Library.RefreshAsync();
        var id = Guid.NewGuid();
        var mine = _teams.Row(id.ToString(), new SavedQueryList([Mine(id, "Top")], []));

        Assert.Null(QueryMoveSelection.Of([mine, _teams.Row("Q-1")]));
        Assert.Null(QueryMoveSelection.Of([_teams.Rows()[1]]));
        Assert.Null(QueryMoveSelection.Of([]));
    }

    [Fact]
    public async Task AMoveGoesToMyQueriesAndTheOtherTeams()
    {
        await _teams.Library.RefreshAsync();

        var requests = _teams.Library.MoveRules.Requests(_teams.Selection("Q-1"));

        Assert.Equal([null, QueryMoveFixture.Beta], requests.Select(request => request.To.TeamId));
    }

    [Theory]
    [InlineData(TeamRole.Member, null, false)]
    [InlineData(TeamRole.Editor, TeamAccess.WaitingForConfirmation, false)]
    [InlineData(TeamRole.Editor, TeamAccess.KeyStopped, false)]
    [InlineData(TeamRole.Editor, TeamAccess.NoTeamKey, false)]
    [InlineData(TeamRole.Owner, TeamAccess.NoTeamKey, true)]
    [InlineData(TeamRole.Editor, TeamAccess.Ready, true)]
    public async Task OnlyATeamThatTakesChangesNowTakesAMove(TeamRole role, TeamAccess? access, bool takes)
    {
        _teams.Calls.Teams = [QueryMoveFixture.Team(QueryMoveFixture.Acme, role: role, access: access)];
        await _teams.Library.RefreshAsync();

        var rules = _teams.Library.MoveRules;

        Assert.Equal(takes, rules.TakesMoves(QueryMoveFixture.AcmePlace));
        Assert.Equal(takes ? 1 : 0, rules.Requests(_teams.Selection("Q-1")).Count);
    }

    [Fact]
    public async Task ATeamWhosePlanEndedTakesNoMoveAndNoEdit()
    {
        _teams.Calls.Statuses = [new TeamScopeStatus(QueryMoveFixture.Acme, null, true, false, null)];
        await _teams.Library.RefreshAsync();

        Assert.False(_teams.Library.CanEdit(QueryMoveFixture.Acme));
        Assert.True(_teams.Library.CanEdit(QueryMoveFixture.Beta));
        Assert.Empty(_teams.Library.MoveRules.Requests(_teams.Selection("Q-1")));
    }

    [Theory]
    [InlineData("waiting", false)]
    [InlineData("blocked", false)]
    [InlineData("differs", false)]
    [InlineData("refused", true)]
    [InlineData(null, true)]
    public async Task AnItemOnItsWayIsNotEditedOrDeleted(string? state, bool changes)
    {
        QueryMoveState? move = state switch
        {
            "waiting" => new QueryMoveState.Waiting(),
            "blocked" => new QueryMoveState.Blocked("sync.locked"),
            "differs" => QueryMoveFixture.TwoVersions,
            "refused" => new QueryMoveState.Refused("role", false),
            _ => null,
        };
        if (move is not null)
        {
            _teams.Calls.Moves.Add(QueryMoveFixture.Move(move, from: QueryPlace.MyQueries, to: QueryMoveFixture.AcmePlace));
        }

        await _teams.Library.RefreshAsync();
        Assert.Equal(changes, _teams.Library.CanChange(_teams.Row("Q-3")));
        Assert.False(_teams.Library.CanChange(_teams.Rows()[1]));

        _teams.Calls.Statuses = [new TeamScopeStatus(QueryMoveFixture.Acme, null, true, false, null)];
        await _teams.Library.RefreshAsync();
        Assert.False(_teams.Library.CanChange(_teams.Row("Q-3")));
    }

    [Fact]
    public async Task ADropGoesToTheFolderItLandsInOrTheTopLevel()
    {
        await _teams.Library.RefreshAsync();
        var id = Guid.NewGuid();
        var mine = new SavedQueryList([Mine(id, "Top")], []);
        var rows = _teams.Rows(mine);
        var picked = QueryMoveSelection.Of([_teams.Row(id.ToString(), mine)]);
        var rules = _teams.Library.MoveRules;

        string? Folder(string target) => rules.Drop(picked, rows.SelectMany(row => row.Flat).First(row => row.Id == target), rows)?.ToFolder;

        Assert.Equal("F-1", Folder("F-1"));
        Assert.Equal("F-1", Folder("Q-1"));
        Assert.Null(Folder("Q-3"));
        Assert.Equal(QueryMoveFixture.AcmePlace, rules.Drop(picked, rows[1], rows)?.To);
        Assert.Null(rules.Drop(picked, rows[0], rows));
        Assert.Null(rules.Drop(null, rows[1], rows));
        Assert.Equal(id.ToString().ToUpperInvariant(), Assert.Single(picked!.Items).Item.Id);
    }

    [Fact]
    public async Task AFolderOfOneConnectionTakesOnlyItsOwnQueries()
    {
        await _teams.Library.RefreshAsync();
        var folder = new SavedQueryFolder(Guid.NewGuid(), "Mine", null, 0, QueryMoveFixture.Connection);
        var mine = new SavedQueryList([], [folder]);
        var rows = _teams.Rows(mine);
        var target = _teams.Row(folder.Id.ToString(), mine);
        var rules = _teams.Library.MoveRules;

        Assert.Equal(folder.Id.ToString(), rules.Drop(_teams.Selection("Q-1"), target, rows)?.ToFolder);
        Assert.Null(rules.Drop(_teams.Selection("Q-3"), target, rows)?.ToFolder);
        Assert.Equal(QueryPlace.MyQueries, rules.Drop(_teams.Selection("Q-3"), target, rows)?.To);
    }

    [Fact]
    public async Task ARunningMoveStartsNoOther()
    {
        await _teams.Library.RefreshAsync();
        var request = _teams.Library.MoveRules.Requests(_teams.Selection("Q-3"))[0];
        _teams.Calls.MoveGate = new TaskCompletionSource();

        var moving = _teams.Library.MoveQueriesAsync(_teams.Library.Destination(QueryMoveFixture.Acme), request);

        Assert.Equal(QueryMoveMark.Moving, _teams.Row("Q-3").Mark);
        Assert.Empty(_teams.Library.MoveRules.Requests(_teams.Selection("Q-3")));
        _teams.Calls.MoveGate.SetResult();
        await moving;
        Assert.Null(_teams.Row("Q-3").Mark);
    }

    [Fact]
    public void AReadThatChangedNothingIsTheSameRows()
    {
        var id = Guid.NewGuid();
        IReadOnlyList<QueryRow> Rows(string name) => _teams.Rows(new SavedQueryList([Mine(id, name)], []));

        Assert.True(QueryRow.Same(Rows("Top"), Rows("Top")));
        Assert.False(QueryRow.Same(Rows("Top"), Rows("Other")));
    }
}
