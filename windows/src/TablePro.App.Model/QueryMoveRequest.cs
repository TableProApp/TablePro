using TablePro.Interop;

namespace TablePro.App.Model;

// FolderId is where undo puts the item back. QueryCount is a folder's queries at any depth, 0 for a query. Shown is what
// the person sees in a folder whose box only follows theirs, which moves instead of the folder once that holds more.
public sealed record QueryMoveItem(
    TeamItemRef Item,
    string Name,
    string? FolderId,
    int QueryCount,
    IReadOnlyList<string> ConnectionIds,
    IReadOnlyList<QueryMoveItem>? Shown = null)
{
    private IEnumerable<QueryMoveItem> Flat => (Shown ?? []).SelectMany(item => item.Flat).Prepend(this);

    public int ShownQueries => Flat.Count(item => !item.IsFolder);

    public int ShownFolders => Flat.Count(item => item.IsFolder);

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

    // The pane leaves out other connections' queries, so what a folder brings along is counted from everything there is.
    public QueryMoveRequest Counting(IReadOnlyList<QueryPlaceFolder> folders, IReadOnlyList<QueryPlaceQuery> queries)
    {
        ArgumentNullException.ThrowIfNull(folders);
        ArgumentNullException.ThrowIfNull(queries);
        return this with
        {
            Items =
            [
                .. Items.SelectMany(item => Counted(item, folders, queries)),
            ],
        };
    }

    private static IEnumerable<QueryMoveItem> Counted(
        QueryMoveItem item,
        IReadOnlyList<QueryPlaceFolder> folders,
        IReadOnlyList<QueryPlaceQuery> queries)
    {
        if (!item.IsFolder)
        {
            return [item];
        }

        var inside = QueryPlaceFolder.Inside(item.Item.Id, folders);
        QueryPlaceQuery[] held = [.. queries.Where(query => query.FolderId is { } id && inside.Contains(id))];
        if (item.Shown is { } shown && (held.Length > item.ShownQueries || inside.Count > item.ShownFolders))
        {
            return shown.SelectMany(each => Counted(each, folders, queries));
        }

        return
        [
            item with
            {
                QueryCount = held.Length,
                ConnectionIds =
                [
                    .. held.Select(query => query.ConnectionId)
                        .Concat(folders.Where(folder => inside.Contains(folder.Id)).Select(folder => folder.ConnectionId))
                        .OfType<string>()
                        .Distinct(StringComparer.OrdinalIgnoreCase),
                ],
            },
        ];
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
