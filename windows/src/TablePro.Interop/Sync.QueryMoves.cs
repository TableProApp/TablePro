using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A person's own queries, or a team's library by its scope name. An id can be in several places at once.
public sealed record QueryPlace(string? TeamId)
{
    public static QueryPlace MyQueries { get; } = new((string?)null);

    public bool IsMyQueries => TeamId is null;
}

public sealed record RefusedQueryMove(TeamItemRef Item, string Code);

// Counts what a folder brought with it. Waiting items are on their way and GetQueryMovesAsync lists them; Refused ones
// are only where they were; KeptBoth ones stay in both places, and their move is over. Problem says why items wait.
public sealed record QueryMoveAnswer(
    int Moved,
    int Waiting,
    IReadOnlyList<RefusedQueryMove> Refused,
    IReadOnlyList<TeamItemRef> KeptBoth,
    string? Problem);

// One copy of an item whose move asks; Digest names it in the answer.
public sealed record QueryCopy(string Digest, string Name, string Query, string? Keyword, string? ConnectionId);

public abstract record QueryMoveState
{
    private QueryMoveState()
    {
    }

    // The copy it leaves is hidden.
    public sealed record Waiting : QueryMoveState;

    // Goes on by itself once Code no longer holds.
    public sealed record Blocked(string Code) : QueryMoveState;

    // KeepsBoth: keeping the source leaves the other copy too. NewerFields: My Queries has no place for some fields a
    // newer app wrote.
    public sealed record Differs(
        QueryCopy Source,
        QueryCopy Target,
        IReadOnlyList<string> Fields,
        bool SourceChanged,
        bool TargetChanged,
        bool KeepsBoth,
        bool NewerFields) : QueryMoveState;

    // Over, and listed until it is dismissed or moved again.
    public sealed record Refused(string Code, bool KeptBoth) : QueryMoveState;

    // The other copy was deleted elsewhere, so the core put this one back. Listed until it is dismissed.
    public sealed record CameBack : QueryMoveState;
}

// HasSource is false once From no longer has the item, so there is nothing to take back.
public sealed record QueryMoveStatus(
    TeamItemRef Item,
    string? Name,
    QueryPlace From,
    QueryPlace To,
    bool HasSource,
    QueryMoveState State);

public enum QueryMoveKeep
{
    // Also takes back a move that waits or is blocked.
    Source,

    // Only for a move that asks.
    Target,
}

// Moving saved queries and folders between My Queries and the teams (core ADR 0157), and a team's own query edited where
// it is.
public sealed partial class TableProSync
{
    // Each folder goes with everything in it, into toFolder or the top level of to. Undo is a move back.
    public async Task<QueryMoveAnswer> MoveSavedQueriesAsync(
        TeamLibraryOwner owner,
        QueryPlace from,
        QueryPlace to,
        string? toFolder,
        IReadOnlyList<TeamItemRef> items)
    {
        var expected = Owner(owner);
        ArgumentNullException.ThrowIfNull(from);
        ArgumentNullException.ThrowIfNull(to);
        ArgumentNullException.ThrowIfNull(items);
        Native.TeamLibraryItemRef[] refs = [.. items.Select(Mapping.ItemRef)];
        var (source, target) = (Mapping.Place(from), Mapping.Place(to));
        return Mapping.Moved(await CoreCall.RunAsync(
            () => _service.MoveSavedQueries(expected, source, target, toFolder, refs)).ConfigureAwait(false));
    }

    public async Task<IReadOnlyList<QueryMoveStatus>> GetQueryMovesAsync(TeamLibraryOwner owner)
    {
        var expected = Owner(owner);
        return [.. (await CoreCall.RunAsync(() => _service.QueryMoves(expected)).ConfigureAwait(false)).Select(Mapping.Move)];
    }

    // Seen is what Differs showed, null for a move that did not ask; sync.changed once either copy is another one. True
    // when both copies stay.
    public async Task<bool> AnswerQueryMoveAsync(
        TeamLibraryOwner owner,
        QueryMoveStatus move,
        QueryMoveState.Differs? seen,
        QueryMoveKeep keep)
    {
        var expected = Owner(owner);
        ArgumentNullException.ThrowIfNull(move);
        var item = Mapping.ItemRef(move.Item);
        var (from, to) = (Mapping.Place(move.From), Mapping.Place(move.To));
        var shown = seen is null ? null : new Native.QueryMoveSeenArg(seen.Source.Digest, seen.Target.Digest);
        var copy = keep == QueryMoveKeep.Source ? Native.QueryMoveKeepTag.Source : Native.QueryMoveKeepTag.Target;
        return await CoreCall.RunAsync(() => _service.AnswerQueryMove(expected, item, from, to, shown, copy))
            .ConfigureAwait(false);
    }

    // Deletes no copy.
    public Task DismissQueryMoveAsync(TeamLibraryOwner owner, QueryMoveStatus move)
    {
        var expected = Owner(owner);
        ArgumentNullException.ThrowIfNull(move);
        var item = Mapping.ItemRef(move.Item);
        var (from, to) = (Mapping.Place(move.From), Mapping.Place(move.To));
        return CoreCall.RunAsync(() => _service.DismissQueryMove(expected, item, from, to));
    }

    // Opened is the query as the editor showed it before the change. A field this edit left alone keeps what a teammate
    // made of it since; one both changed is a conflict.
    public async Task<TeamPublish> SaveTeamQueryAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamQueryEdit opened,
        TeamQueryEdit edited)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(opened);
        ArgumentNullException.ThrowIfNull(edited);
        Native.TeamQueryEditArg[] queries = [new(Mapping.Query(opened), Mapping.Query(edited))];
        return Mapping.Publish(await CoreCall.RunAsync(
            () => _service.SaveTeamQueries(expected, teamId, [], queries)).ConfigureAwait(false));
    }

    // Null once the team no longer has it, or while this computer cannot open the team.
    public async Task<TeamItem?> GetTeamItemAsync(TeamLibraryOwner owner, string teamId, TeamItemRef item)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(item);
        var named = Mapping.ItemRef(item);
        return await CoreCall.RunAsync(() => _service.TeamLibraryItem(expected, teamId, named)).ConfigureAwait(false)
            is { } found ? Mapping.Item(found) : null;
    }

    // The copies, whose ids are new.
    public async Task<IReadOnlyList<TeamItemRef>> CopyTeamItemsToMyQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(items);
        Native.TeamLibraryItemRef[] refs = [.. items.Select(Mapping.ItemRef)];
        var copies = await CoreCall.RunAsync(() => _service.CopyTeamItemsToMyQueries(expected, teamId, refs))
            .ConfigureAwait(false);
        return [.. copies.Select(Mapping.Ref)];
    }
}
