using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// Publish of every saved query beside single moves.
public sealed class TeamQueryPublishTests
{
    private readonly QueryMoveFixture _teams = new();
    private readonly Guid _loose = Guid.NewGuid();

    private Task<SavedQueryContents> Mine() => Task.FromResult(new SavedQueryContents(
        [
            new StoredSavedQuery(_loose, "Loose", "SELECT 3", null, null, null, 0),
            new StoredSavedQuery(Guid.NewGuid(), "Other", "SELECT 9", null, null, null, 1),
        ],
        []));

    [Theory]
    [InlineData("waiting", 1)]
    [InlineData("blocked", 1)]
    [InlineData("differs", 1)]
    [InlineData("refused", 2)]
    [InlineData("came back", 2)]
    public async Task WhatIsOnItsWayStaysOutOfAPublish(string name, int sent)
    {
        await _teams.Library.RefreshAsync();
        _teams.Calls.Moves.Add(QueryMoveFixture.Move(
            name switch
            {
                "waiting" => new QueryMoveState.Waiting(),
                "blocked" => new QueryMoveState.Blocked("sync.locked"),
                "differs" => QueryMoveFixture.TwoVersions,
                "refused" => new QueryMoveState.Refused("role", false),
                _ => new QueryMoveState.CameBack(),
            },
            _loose.ToString(),
            QueryPlace.MyQueries,
            QueryMoveFixture.AcmePlace));

        await _teams.Library.PublishSavedQueriesAsync(_teams.Library.Destination(QueryMoveFixture.Beta), Mine);

        Assert.Contains($"publish team_beta 0 folders {sent} queries", _teams.Calls.Calls);
    }

    [Fact]
    public async Task APublishSaysHowManyItemsAMoveHas()
    {
        await _teams.Library.RefreshAsync();
        var destination = _teams.Library.Destination(QueryMoveFixture.Beta);
        Assert.Equal(0, (await _teams.Library.PublishSavedQueriesAsync(destination, Mine)).LeftOut);

        _teams.Calls.Moves.Add(QueryMoveFixture.Move(
            new QueryMoveState.Waiting(), _loose.ToString(), QueryPlace.MyQueries, QueryMoveFixture.AcmePlace));
        // The core names what a move took since, and may name the same one again.
        _teams.Calls.Publish = new TeamPublish(1, 0, 0, null, LeftOut:
        [
            new TeamItemRef(TeamItemKind.Query, _loose.ToString().ToUpperInvariant()),
            new TeamItemRef(TeamItemKind.Folder, "F-1"),
        ]);

        var outcome = await _teams.Library.PublishSavedQueriesAsync(destination, Mine);

        Assert.Equal(new TeamPublishOutcome.Published(1) { LeftOut = 2 }, outcome);
    }

    [Fact]
    public async Task APublishReadsItsListAfterTheKeysAndTheRunningMoves()
    {
        _teams.Calls.Teams =
        [
            QueryMoveFixture.Team(QueryMoveFixture.Acme, role: TeamRole.Owner, access: TeamAccess.NoTeamKey),
            QueryMoveFixture.Team(QueryMoveFixture.Beta),
        ];
        await _teams.Library.RefreshAsync();
        _teams.Calls.MoveGate = new TaskCompletionSource();
        var row = _teams.Rows()[2].Children.First(each => each.Id == "Q-3");
        var moving = _teams.Library.MoveQueriesAsync(
            _teams.Library.Destination(QueryMoveFixture.Beta),
            _teams.Library.MoveRules.Request(QueryMoveSelection.Of([row]), QueryPlace.MyQueries)!);
        IReadOnlyList<string>? before = null;

        var publishing = _teams.Library.PublishSavedQueriesAsync(
            _teams.Library.Destination(QueryMoveFixture.Acme),
            () =>
            {
                before = _teams.Calls.Calls;
                return Mine();
            });
        Assert.Null(before);
        _teams.Calls.MoveGate.SetResult();
        await moving;
        await publishing;

        Assert.NotNull(before);
        Assert.Contains("create team_acme", before);
        Assert.Equal("moves", before[^1]);
        Assert.Contains("publish team_acme 0 folders 2 queries", _teams.Calls.Calls);
    }
}
