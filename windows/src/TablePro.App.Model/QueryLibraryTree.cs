using TablePro.Interop;

namespace TablePro.App.Model;

public enum QueryRowKind
{
    // My Queries or one team, which show as sections once a team shows.
    Section,
    Folder,
    Query,
}

// A row of the saved queries pane. One of Query and Folder is set for this person's own item, one of TeamQuery and
// TeamFolder for a team's, and Team for a team's section.
public sealed record QueryRow(QueryPlace Place, QueryRowKind Kind, string Id, string Name)
{
    public SavedQuery? Query { get; init; }

    public SavedQueryFolder? Folder { get; init; }

    public TeamQuery? TeamQuery { get; init; }

    public TeamFolder? TeamFolder { get; init; }

    public TeamView? Team { get; init; }

    public string? FolderId { get; init; }

    public string? ConnectionId { get; init; }

    public QueryMoveMark? Mark { get; init; }

    public IReadOnlyList<QueryRow> Children { get; init; } = [];

    // Names the row across a rebuild.
    public string RowId => string.Join('\n', Place.TeamId, Kind, Id.ToLowerInvariant());

    public QueryItemKey? Key => Kind switch
    {
        QueryRowKind.Folder => new QueryItemKey(TeamItemKind.Folder, Id),
        QueryRowKind.Query => new QueryItemKey(TeamItemKind.Query, Id),
        _ => null,
    };

    public string? Sql => Query?.Sql ?? TeamQuery?.Sql;

    public IEnumerable<QueryRow> Flat => Children.SelectMany(child => child.Flat).Prepend(this);

    // A record compares its list by reference, and a pane that rebuilds on every read loses its focus.
    public static bool Same(IReadOnlyList<QueryRow> one, IReadOnlyList<QueryRow> other)
    {
        ArgumentNullException.ThrowIfNull(one);
        ArgumentNullException.ThrowIfNull(other);
        return one.Count == other.Count && one.Zip(other).All(pair => Same(pair.First, pair.Second));
    }

    private static bool Same(QueryRow one, QueryRow other) =>
        one with { Children = [], Team = null } == other with { Children = [], Team = null }
        && one.Team?.Name == other.Team?.Name
        && one.Team?.Encryption == other.Team?.Encryption
        && one.Team?.WaitingItems == other.Team?.WaitingItems
        && Same(one.Children, other.Children);
}

public static class QueryLibraryTree
{
    // My Queries alone has no section title, as while signed out.
    public static IReadOnlyList<QueryRow> Build(SavedQueryList mine, IReadOnlyList<TeamView> teams, QueryMoveList moves)
    {
        ArgumentNullException.ThrowIfNull(mine);
        ArgumentNullException.ThrowIfNull(teams);
        ArgumentNullException.ThrowIfNull(moves);
        var own = Visible(SavedQueryTree.Build(mine).Select(Own), moves);
        if (teams.Count == 0)
        {
            return own;
        }

        return
        [
            new QueryRow(QueryPlace.MyQueries, QueryRowKind.Section, string.Empty, string.Empty) { Children = own },
            .. teams.Select(team => new QueryRow(
                new QueryPlace(team.TeamId),
                QueryRowKind.Section,
                team.TeamId,
                team.Name ?? string.Empty)
            {
                Team = team,
                Children = Visible(Shared(team), moves),
            }),
        ];
    }

    // A team's folders as a folder picker lists them, each beside the id the team knows it by, which needn't be a Guid.
    public static IReadOnlyList<(string Id, SavedQueryFolderChoice Choice)> Folders(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        List<(string, SavedQueryFolderChoice)> choices = [];
        void Walk(IEnumerable<QueryRow> rows, string? above, int depth)
        {
            foreach (var folder in rows.Where(row => row.Kind == QueryRowKind.Folder))
            {
                var path = above is null ? folder.Name : above + SavedQueryTree.PathSeparator + folder.Name;
                choices.Add((folder.Id, new SavedQueryFolderChoice(Guid.NewGuid(), folder.Name, path, depth)));
                Walk(folder.Children, path, depth + 1);
            }
        }

        Walk(Shared(team), null, 0);
        return choices;
    }

    private static QueryRow Own(SavedQueryNode node) => node.Folder is { } folder
        ? new QueryRow(QueryPlace.MyQueries, QueryRowKind.Folder, folder.Id.ToString(), folder.Name)
        {
            Folder = folder,
            FolderId = folder.ParentId?.ToString(),
            ConnectionId = folder.ConnectionId?.ToString(),
            Children = [.. node.Children.Select(Own)],
        }
        : new QueryRow(QueryPlace.MyQueries, QueryRowKind.Query, node.Query!.Id.ToString(), node.Name)
        {
            Query = node.Query,
            FolderId = node.Query.FolderId?.ToString(),
        };

    private static List<QueryRow> Shared(TeamView team)
    {
        var place = new QueryPlace(team.TeamId);
        var parents = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase);
        foreach (var folder in team.Folders)
        {
            parents.TryAdd(folder.Id, folder.ParentId);
        }

        // The top level for a folder the team doesn't have, or one whose parents lead back to it.
        string? Home(string? id)
        {
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            for (var at = id; at is not null; at = parents[at])
            {
                if (!parents.ContainsKey(at))
                {
                    return at == id ? null : id;
                }

                if (!seen.Add(at))
                {
                    return null;
                }
            }

            return id;
        }

        List<QueryRow> Level(string? parent) =>
        [
            .. team.Folders.Where(folder => Same(Home(folder.ParentId), parent)).Select(folder =>
                new QueryRow(place, QueryRowKind.Folder, folder.Id, folder.Name)
                {
                    TeamFolder = folder,
                    FolderId = folder.ParentId,
                    Children = Level(folder.Id),
                }),
            .. team.Queries.Where(query => Same(Home(query.FolderId), parent)).Select(query =>
                new QueryRow(place, QueryRowKind.Query, query.Id, query.Name)
                {
                    TeamQuery = query,
                    FolderId = query.FolderId,
                    ConnectionId = query.ConnectionId,
                }),
        ];

        return Level(null);
    }

    private static bool Same(string? one, string? other) => string.Equals(one, other, StringComparison.OrdinalIgnoreCase);

    // Without the copies a move is taking away. What sits in a folder on its way shows at the folder's level.
    private static List<QueryRow> Visible(IEnumerable<QueryRow> rows, QueryMoveList moves)
    {
        List<QueryRow> visible = [];
        foreach (var row in rows)
        {
            var children = Visible(row.Children, moves);
            if (row.Key is not { } key || !moves.Hides(key, row.Place))
            {
                visible.Add(row with { Children = children, Mark = row.Key is { } item ? moves.Mark(item, row.Place) : null });
            }
            else
            {
                visible.AddRange(children);
            }
        }

        return visible;
    }
}
