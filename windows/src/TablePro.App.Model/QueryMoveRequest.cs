using TablePro.Interop;

namespace TablePro.App.Model;

// FolderId is where undo puts the item back. QueryCount is a folder's queries at any depth, 0 for a query.
// HiddenCount are those of them the pane doesn't show, since they belong to another connection.
public sealed record QueryMoveItem(
    TeamItemRef Item,
    string Name,
    string? FolderId,
    int QueryCount,
    IReadOnlyList<string> ConnectionIds,
    int HiddenCount = 0)
{
    public QueryItemKey Key => QueryItemKey.Of(Item);

    public bool IsFolder => Item.Kind == TeamItemKind.Folder;
}

public sealed record QueryMoveRequest(
    IReadOnlyList<QueryMoveItem> Items,
    QueryPlace From,
    QueryPlace To,
    string? ToFolder = null)
{
    public IReadOnlyList<string> TeamIds => [.. new[] { From.TeamId, To.TeamId }.OfType<string>()];

    // One move per folder the items came from, since a move lands everything in one.
    public IReadOnlyList<QueryMoveRequest> Undoing =>
    [
        .. Items.GroupBy(item => item.FolderId, StringComparer.OrdinalIgnoreCase)
            .Select(group => new QueryMoveRequest(
                [.. group.Select(item => item with { FolderId = ToFolder })],
                To,
                From,
                group.Key)),
    ];

    // Null when nothing is left, which leaves nothing to undo.
    public QueryMoveRequest? Without(IReadOnlySet<QueryItemKey> items)
    {
        ArgumentNullException.ThrowIfNull(items);
        QueryMoveItem[] left = [.. Items.Where(item => !items.Contains(item.Key))];
        return left.Length == 0 ? null : this with { Items = left };
    }

    public static bool IsOf(string connectionId, Guid connection) =>
        Guid.TryParse(connectionId, out var id) && id == connection;

    // The pane leaves out other connections' queries, so what a folder brings along is counted from everything there is.
    public QueryMoveRequest Counting(
        IReadOnlyList<QueryPlaceFolder> folders,
        IReadOnlyList<QueryPlaceQuery> queries,
        Guid shownConnection)
    {
        ArgumentNullException.ThrowIfNull(folders);
        ArgumentNullException.ThrowIfNull(queries);
        return this with
        {
            Items =
            [
                .. Items.Select(item =>
                {
                    if (!item.IsFolder)
                    {
                        return item;
                    }

                    var inside = QueryPlaceFolder.Inside(item.Item.Id, folders);
                    QueryPlaceQuery[] held = [.. queries.Where(query => query.FolderId is { } id && inside.Contains(id))];
                    return item with
                    {
                        QueryCount = held.Length,
                        // A team's queries all show, whatever connection they belong to.
                        HiddenCount = From.IsMyQueries
                            ? held.Count(query => query.ConnectionId is { } id && !IsOf(id, shownConnection))
                            : 0,
                        ConnectionIds =
                        [
                            .. held.Select(query => query.ConnectionId)
                                .Concat(folders.Where(folder => inside.Contains(folder.Id)).Select(folder => folder.ConnectionId))
                                .OfType<string>()
                                .Distinct(StringComparer.OrdinalIgnoreCase),
                        ],
                    };
                }),
            ],
        };
    }
}

// A place's folders and queries as a count needs them.
public sealed record QueryPlaceFolder(string Id, string? ParentId, string? ConnectionId)
{
    // The folder and every folder below it.
    public static IReadOnlySet<string> Inside(string id, IReadOnlyList<QueryPlaceFolder> folders)
    {
        ArgumentNullException.ThrowIfNull(folders);
        var inside = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { id };
        int before;
        do
        {
            before = inside.Count;
            inside.UnionWith(folders
                .Where(folder => folder.ParentId is { } parent && inside.Contains(parent))
                .Select(folder => folder.Id)
                .ToList());
        }
        while (inside.Count > before);

        return inside;
    }
}

public sealed record QueryPlaceQuery(string? FolderId, string? ConnectionId);
