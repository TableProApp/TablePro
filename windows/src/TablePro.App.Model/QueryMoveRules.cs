using TablePro.Interop;

namespace TablePro.App.Model;

// The rows picked, as one move: all from one place, without what goes along inside a picked folder.
public sealed record QueryMoveSelection(QueryPlace Place, IReadOnlyList<QueryMoveItem> Items)
{
    // Null for rows of two places, and for none. A section's title is no item of its own.
    public static QueryMoveSelection? Of(IEnumerable<QueryRow> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        QueryRow[] picked = [.. rows.Where(row => row.Kind != QueryRowKind.Section)];
        if (picked.Length == 0 || picked.Any(row => row.Place != picked[0].Place))
        {
            return null;
        }

        var inside = picked.SelectMany(row => row.Children).SelectMany(row => row.Flat).Select(row => row.Key).ToHashSet();
        return new QueryMoveSelection(
            picked[0].Place,
            [
                .. picked.Where(row => !inside.Contains(row.Key)).DistinctBy(row => row.Key).Select(row => new QueryMoveItem(
                    new TeamItemRef(
                        row.Kind == QueryRowKind.Folder ? TeamItemKind.Folder : TeamItemKind.Query,
                        // An own id goes to a team as the publish writes it.
                        row.Place.IsMyQueries ? row.Id.ToUpperInvariant() : row.Id),
                    row.Name,
                    row.FolderId,
                    0,
                    row.ConnectionId is { } connection ? [connection] : [])),
            ]);
    }
}

// Teams are those that take a move now.
public sealed record QueryMoveRules(QueryMoveList Moves, IReadOnlyList<TeamView> Teams)
{
    public static QueryMoveRules None { get; } = new(QueryMoveList.Empty, []);

    public bool TakesMoves(QueryPlace place)
    {
        ArgumentNullException.ThrowIfNull(place);
        return place.TeamId is not { } id || Teams.Any(team => team.TeamId == id);
    }

    public QueryMoveRequest? Request(QueryMoveSelection? selection, QueryPlace to, string? toFolder = null) =>
        selection is not null && to != selection.Place && TakesMoves(to) && TakesMoves(selection.Place)
        && selection.Items.All(item => Moves.CanMove(item.Key, selection.Place))
            ? new QueryMoveRequest(selection.Items, selection.Place, to, toFolder)
            : null;

    // My Queries first, then each team.
    public IReadOnlyList<QueryMoveRequest> Requests(QueryMoveSelection? selection) =>
    [
        .. Teams.Select(team => new QueryPlace(team.TeamId))
            .Prepend(QueryPlace.MyQueries)
            .Select(place => Request(selection, place))
            .OfType<QueryMoveRequest>(),
    ];

    // The move of the one row picked.
    public QueryMoveStatus? Status(QueryMoveSelection? selection) =>
        selection is { Items: [var item] } && !Moves.IsRunning(item.Key, selection.Place)
            ? Moves.Find(item.Key, selection.Place)
            : null;

    // Onto a section's title, a folder, or a query, which stands for the folder it is in. A drop inside one place does
    // nothing.
    public QueryMoveRequest? Drop(QueryMoveSelection? selection, QueryRow target, IReadOnlyList<QueryRow> rows)
    {
        ArgumentNullException.ThrowIfNull(target);
        ArgumentNullException.ThrowIfNull(rows);
        var folder = target.Kind switch
        {
            QueryRowKind.Folder => target,
            QueryRowKind.Query => rows.SelectMany(row => row.Flat).FirstOrDefault(row =>
                row.Kind == QueryRowKind.Folder && row.Place == target.Place && row.Children.Any(child => child.RowId == target.RowId)),
            _ => null,
        };
        return selection is null
            ? null
            : Request(selection, target.Place, folder is not null && Holds(folder, selection) ? folder.Id : null);
    }

    // A folder in My Queries that is one connection's takes only that connection's queries; the rest go to the top level.
    private static bool Holds(QueryRow folder, QueryMoveSelection selection) =>
        !folder.Place.IsMyQueries || folder.ConnectionId is not { } connection
        || selection.Items.All(item => !item.IsFolder && item.ConnectionIds is [var only]
            && string.Equals(only, connection, StringComparison.OrdinalIgnoreCase));
}
