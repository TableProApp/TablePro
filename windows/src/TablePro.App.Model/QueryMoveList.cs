using TablePro.Interop;

namespace TablePro.App.Model;

// The core matches ids without case, so a key holds them in lower case.
public sealed record QueryItemKey
{
    public QueryItemKey(TeamItemKind kind, string id)
    {
        ArgumentNullException.ThrowIfNull(id);
        Kind = kind;
        Id = id.ToLowerInvariant();
    }

    public TeamItemKind Kind { get; }

    public string Id { get; }

    public static QueryItemKey Of(TeamItemRef item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return new QueryItemKey(item.Kind, item.Id);
    }
}

public enum QueryMoveMark
{
    Moving,
    Paused,
    TwoVersions,
    NotMoved,
    PutBack,
}

public static class QueryMoveStatuses
{
    public static bool IsOver(this QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return move.State is QueryMoveState.Refused or QueryMoveState.CameBack || !move.HasSource;
    }

    public static bool NeedsPerson(this QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return move.State is not QueryMoveState.Waiting || !move.HasSource;
    }

    // Taking a move back needs the copy it started from.
    public static bool CanCancel(this QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return move is { HasSource: true, State: QueryMoveState.Waiting or QueryMoveState.Blocked };
    }

    public static bool IsSameMove(this QueryMoveStatus move, QueryMoveStatus other)
    {
        ArgumentNullException.ThrowIfNull(move);
        ArgumentNullException.ThrowIfNull(other);
        return QueryItemKey.Of(move.Item) == QueryItemKey.Of(other.Item) && move.From == other.From && move.To == other.To;
    }
}

// The moves the core lists, and those the app asked for that it has not answered yet. An id can be in several places at
// once, so each question names the place too.
public sealed class QueryMoveList(
    IReadOnlyList<QueryMoveStatus> moves,
    IReadOnlySet<(QueryItemKey Item, QueryPlace Place)> running)
{
    public static QueryMoveList Empty { get; } = new([], new HashSet<(QueryItemKey, QueryPlace)>());

    public IReadOnlyList<QueryMoveStatus> Moves => moves;

    public IReadOnlyList<QueryMoveStatus> NeedingPerson => [.. moves.Where(move => move.NeedsPerson())];

    public QueryMoveStatus? Find(QueryItemKey item, QueryPlace place) =>
        moves.FirstOrDefault(move => QueryItemKey.Of(move.Item) == item && (move.From == place || move.To == place));

    public QueryMoveStatus? Find(QueryMoveStatus move) => moves.FirstOrDefault(each => each.IsSameMove(move));

    public bool IsRunning(QueryItemKey item, QueryPlace place) => running.Contains((item, place));

    public bool Hides(QueryItemKey item, QueryPlace place) => moves.Any(move =>
        QueryItemKey.Of(move.Item) == item && move.From == place && move.HasSource && move.State is QueryMoveState.Waiting);

    public QueryMoveMark? Mark(QueryItemKey item, QueryPlace place) =>
        IsRunning(item, place) ? QueryMoveMark.Moving : Find(item, place)?.State switch
        {
            QueryMoveState.Waiting => QueryMoveMark.Moving,
            QueryMoveState.Blocked => QueryMoveMark.Paused,
            QueryMoveState.Differs => QueryMoveMark.TwoVersions,
            QueryMoveState.Refused => QueryMoveMark.NotMoved,
            QueryMoveState.CameBack => QueryMoveMark.PutBack,
            _ => null,
        };

    // An item still on its way starts no other move.
    public bool CanMove(QueryItemKey item, QueryPlace place) =>
        !IsRunning(item, place) && (Find(item, place)?.IsOver() ?? true);

    // The store still has the source copy of these, and sending that would write over the team's.
    public static IReadOnlySet<QueryItemKey> LeftOutOfPublish(IEnumerable<QueryMoveStatus> moves) => moves
        .Where(move => move.State is QueryMoveState.Waiting or QueryMoveState.Blocked or QueryMoveState.Differs)
        .Select(move => QueryItemKey.Of(move.Item))
        .ToHashSet();
}
