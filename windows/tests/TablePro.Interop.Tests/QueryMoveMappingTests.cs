using Native = TablePro.Interop.Native;

namespace TablePro.Interop.Tests;

public sealed class QueryMoveMappingTests
{
    private static readonly Native.TeamLibraryItemRef Item = new(Native.TeamLibraryKindTag.Query, "Q-1");

    private static Native.QueryMoveStatusInfo Status(Native.QueryMoveStateTag state) => new(
        Item,
        "Revenue",
        new Native.QueryPlaceTag.MyQueries(),
        new Native.QueryPlaceTag.Team("team_1"),
        true,
        state);

    [Fact]
    public void APlaceCrossesBothWays() => Assert.All(
        new[] { QueryPlace.MyQueries, new QueryPlace("team_1") },
        place => Assert.Equal(place, Mapping.Place(Mapping.Place(place))));

    [Fact]
    public void AMoveSaysWhatWasRefusedAndWhatStaysInBothPlaces()
    {
        var moved = Mapping.Moved(new Native.QueryMoveInfo(
            3,
            1,
            [new Native.RefusedQueryMoveInfo(Item, "sync.team_library.item_gone")],
            [new Native.TeamLibraryItemRef(Native.TeamLibraryKindTag.Folder, "F-1")],
            "sync.network"));

        Assert.Equal((3, 1, "sync.network"), (moved.Moved, moved.Waiting, moved.Problem));
        Assert.Equal(
            new RefusedQueryMove(new TeamItemRef(TeamItemKind.Query, "Q-1"), "sync.team_library.item_gone"),
            Assert.Single(moved.Refused));
        Assert.Equal(new TeamItemRef(TeamItemKind.Folder, "F-1"), Assert.Single(moved.KeptBoth));
    }

    [Fact]
    public void APublishNamesWhatItLeftToTheMoves()
    {
        var publish = Mapping.Publish(new Native.TeamPublishInfo(1, 0, 0, null, null, [Item]));

        Assert.Equal(new TeamItemRef(TeamItemKind.Query, "Q-1"), Assert.Single(publish.LeftOut!));
    }

    [Fact]
    public void EachStateKeepsItsCode()
    {
        Assert.IsType<QueryMoveState.Waiting>(Mapping.Move(Status(new Native.QueryMoveStateTag.Waiting())).State);
        Assert.IsType<QueryMoveState.CameBack>(Mapping.Move(Status(new Native.QueryMoveStateTag.CameBack())).State);
        Assert.Equal(
            new QueryMoveState.Blocked("sync.locked"),
            Mapping.Move(Status(new Native.QueryMoveStateTag.Blocked("sync.locked"))).State);
        Assert.Equal(
            new QueryMoveState.Refused("role", true),
            Mapping.Move(Status(new Native.QueryMoveStateTag.Refused("role", true))).State);
    }

    [Fact]
    public void TwoVersionsKeepTheDigestsTheAnswerNames()
    {
        var move = Mapping.Move(Status(new Native.QueryMoveStateTag.Differs(
            new Native.QueryCopyInfo("s", "Revenue", "SELECT 1", null, "C-1"),
            new Native.QueryCopyInfo("t", "Revenue 2", "SELECT 2", "rev", null),
            ["name", "query"],
            true,
            false,
            true,
            false)));

        var differs = Assert.IsType<QueryMoveState.Differs>(move.State);
        Assert.Equal((QueryPlace.MyQueries, new QueryPlace("team_1")), (move.From, move.To));
        Assert.Equal(new QueryCopy("s", "Revenue", "SELECT 1", null, "C-1"), differs.Source);
        Assert.Equal(new QueryCopy("t", "Revenue 2", "SELECT 2", "rev", null), differs.Target);
        Assert.Equal(["name", "query"], differs.Fields);
        Assert.Equal((true, false, true, false),
            (differs.SourceChanged, differs.TargetChanged, differs.KeepsBoth, differs.NewerFields));
    }
}
