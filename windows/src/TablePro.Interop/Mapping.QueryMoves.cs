using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    public static Native.QueryPlaceTag Place(QueryPlace place) => place.TeamId is { } team
        ? new Native.QueryPlaceTag.Team(team)
        : new Native.QueryPlaceTag.MyQueries();

    public static QueryPlace Place(Native.QueryPlaceTag place) => place switch
    {
        Native.QueryPlaceTag.Team team => new QueryPlace(team.TeamId),
        _ => QueryPlace.MyQueries,
    };

    public static TeamItemRef Ref(Native.TeamLibraryItemRef item) => new(Kind(item.Kind), item.Id);

    public static Native.TeamQueryArg Query(TeamQueryEdit query) => new(
        query.Id,
        query.Name,
        query.Query,
        query.Keyword,
        query.FolderId,
        query.ConnectionId,
        query.SortOrder);

    public static QueryMoveAnswer Moved(Native.QueryMoveInfo moved) => new(
        checked((int)moved.Moved),
        checked((int)moved.Waiting),
        [.. moved.Refused.Select(refused => new RefusedQueryMove(Ref(refused.Item), refused.Code))],
        [.. moved.KeptBoth.Select(Ref)],
        moved.Problem);

    public static QueryMoveStatus Move(Native.QueryMoveStatusInfo move) => new(
        Ref(move.Item),
        move.Name,
        Place(move.From),
        Place(move.To),
        move.HasSource,
        move.State switch
        {
            Native.QueryMoveStateTag.Waiting => new QueryMoveState.Waiting(),
            Native.QueryMoveStateTag.Blocked blocked => new QueryMoveState.Blocked(blocked.Code),
            Native.QueryMoveStateTag.Differs differs => new QueryMoveState.Differs(
                Copy(differs.Source),
                Copy(differs.Target),
                [.. differs.Fields],
                differs.SourceChanged,
                differs.TargetChanged,
                differs.KeepsBoth,
                differs.NewerFields),
            Native.QueryMoveStateTag.Refused refused => new QueryMoveState.Refused(refused.Code, refused.KeptBoth),
            Native.QueryMoveStateTag.CameBack => new QueryMoveState.CameBack(),
            _ => throw new ArgumentOutOfRangeException(nameof(move)),
        });

    private static QueryCopy Copy(Native.QueryCopyInfo copy) =>
        new(copy.Digest, copy.Name, copy.Query, copy.Keyword, copy.ConnectionId);
}
