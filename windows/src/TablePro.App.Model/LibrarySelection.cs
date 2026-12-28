using TablePro.Interop;

namespace TablePro.App.Model;

// Selection mode checks connections, not rows: a connection listed in two sections is checked on both or neither.
public sealed class LibrarySelection
{
    private readonly HashSet<Guid> _ids = [];
    private readonly HashSet<(string Team, string Id)> _teamRows = [];

    public int Count => _ids.Count;

    public bool IsChecked(LibraryNode row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return row.TeamConnection is { } shared
            ? _teamRows.Contains(Key(shared))
            : row is { Kind: LibraryNodeKind.Connection, Id: { } id } && _ids.Contains(id);
    }

    public void Apply(IEnumerable<LibraryNode> checkedRows, IEnumerable<LibraryNode> uncheckedRows)
    {
        ArgumentNullException.ThrowIfNull(checkedRows);
        ArgumentNullException.ThrowIfNull(uncheckedRows);
        foreach (var id in ConnectionIds(uncheckedRows))
        {
            _ids.Remove(id);
        }

        foreach (var id in ConnectionIds(checkedRows))
        {
            _ids.Add(id);
        }

        _teamRows.ExceptWith(TeamKeys(uncheckedRows));
        _teamRows.UnionWith(TeamKeys(checkedRows));
    }

    // In the library's order, so a command acts on each connection once.
    public IReadOnlyList<SavedConnection> Connections(LibrarySnapshot snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        return [.. snapshot.Connections.Where(connection => connection.Id is { } id && _ids.Contains(id))];
    }

    // This computer's connections and the team's: no one question covers deleting both.
    public bool IsMixed => _ids.Count > 0 && _teamRows.Count > 0;

    public IReadOnlyList<TeamConnectionRow> TeamRows(IEnumerable<TeamConnectionRow> shown)
    {
        ArgumentNullException.ThrowIfNull(shown);
        return [.. shown.Where(row => _teamRows.Contains(Key(row)))];
    }

    // A connection a rebuild no longer shows, gone or filtered out by a search, stops being checked.
    public void Retain(IEnumerable<LibraryNode> roots)
    {
        ArgumentNullException.ThrowIfNull(roots);
        var shown = Flatten(roots).ToList();
        _ids.IntersectWith(ConnectionIds(shown));
        _teamRows.IntersectWith(TeamKeys(shown));
    }

    public void Clear()
    {
        _ids.Clear();
        _teamRows.Clear();
    }

    private static (string Team, string Id) Key(TeamConnectionRow row) => (row.Team, row.Id);

    private static IEnumerable<(string Team, string Id)> TeamKeys(IEnumerable<LibraryNode> rows) =>
        rows.Select(row => row.TeamConnection).OfType<TeamConnectionRow>().Select(Key);

    private static IEnumerable<Guid> ConnectionIds(IEnumerable<LibraryNode> rows) =>
        rows.Where(row => row.Kind == LibraryNodeKind.Connection && row.Id is not null).Select(row => row.Id!.Value);

    private static IEnumerable<LibraryNode> Flatten(IEnumerable<LibraryNode> nodes) =>
        nodes.SelectMany(node => Flatten(node.Children).Prepend(node));
}
