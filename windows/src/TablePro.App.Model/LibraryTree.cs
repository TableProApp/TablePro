using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum LibraryNodeKind
{
    Favorites,
    Recent,
    AllConnections,
    Group,
    Connection,
    TeamLibrary,
    TeamConnection,
}

// A connection can show in several sections, so a row's identity is its section plus its id.
public sealed class LibraryNode
{
    public LibraryNode(LibraryNodeKind kind, string section, Guid? id, string title)
    {
        Kind = kind;
        Section = section;
        Id = id;
        Title = title;
    }

    public LibraryNodeKind Kind { get; }

    public string Section { get; }

    public Guid? Id { get; }

    public string Title { get; }

    public SavedConnection? Connection { get; init; }

    public ConnectionGroup? Group { get; init; }

    // A team's copy, which the library does not hold: it opens from the team and takes none of the library's edits.
    public TeamConnectionRow? TeamConnection { get; init; }

    public IReadOnlyList<ConnectionTag> Tags { get; init; } = [];

    public List<LibraryNode> Children { get; } = [];

    public string Key => TeamConnection is { } row ? $"{Section}/{Kind}/{row.Team}/{row.Id}" : $"{Section}/{Kind}/{Id}";
}

// First is the key of the first row Reveal opened, for the page to scroll to.
public sealed record LibraryReveal(string Query, IReadOnlySet<string> Collapsed, string? First);

public static class LibraryTree
{
    public const string FavoritesSection = "favorites";
    public const string RecentSection = "recent";
    public const string ConnectionsSection = "connections";
    public const string TeamSection = "team";

    // Sections in the macOS order, Team Library's copies last; a search drops Favorites and Recent and keeps only the
    // groups holding a match.
    public static IReadOnlyList<LibraryNode> Build(
        LibrarySnapshot snapshot,
        string? query,
        Func<string, string> engineName,
        IReadOnlyList<TeamConnectionRow>? team = null)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        ArgumentNullException.ThrowIfNull(engineName);
        var words = ConnectionSearch.Words(query);
        var groups = snapshot.Groups.ToDictionary(group => group.Id);
        var byId = snapshot.Connections
            .Where(connection => connection.Id is not null)
            .ToDictionary(connection => connection.Id!.Value);
        IReadOnlyList<ConnectionTag> TagsOf(SavedConnection connection) =>
            [.. snapshot.Tags.Where(tag => connection.Tags.Contains(tag.Id))];
        bool Matches(SavedConnection connection) =>
            ConnectionSearch.Matches(
                connection,
                GroupPath(connection.GroupId, groups),
                engineName(connection.EngineId),
                words,
                TagsOf(connection).Select(tag => tag.Name));
        LibraryNode ConnectionNode(string section, SavedConnection connection) =>
            new(LibraryNodeKind.Connection, section, connection.Id, connection.Name)
            {
                Connection = connection,
                Tags = TagsOf(connection),
            };

        var roots = new List<LibraryNode>();
        if (words.Count == 0)
        {
            AddSection(roots, LibraryNodeKind.Favorites, FavoritesSection, snapshot.Favorites, byId, ConnectionNode);
            AddSection(roots, LibraryNodeKind.Recent, RecentSection, snapshot.Recent, byId, ConnectionNode);
        }

        var all = new LibraryNode(LibraryNodeKind.AllConnections, ConnectionsSection, null, string.Empty);
        var children = snapshot.Groups.ToLookup(group => group.ParentId);
        var members = snapshot.Connections.ToLookup(connection => connection.GroupId);

        void Fill(LibraryNode parent, Guid? groupId)
        {
            foreach (var group in children[groupId].OrderBy(group => group.Order))
            {
                var node = new LibraryNode(LibraryNodeKind.Group, ConnectionsSection, group.Id, group.Name) { Group = group };
                Fill(node, group.Id);
                if (words.Count == 0 || node.Children.Count > 0)
                {
                    parent.Children.Add(node);
                }
            }

            foreach (var connection in members[groupId].Where(Matches))
            {
                parent.Children.Add(ConnectionNode(ConnectionsSection, connection));
            }
        }

        Fill(all, null);
        if (all.Children.Count > 0 || words.Count == 0)
        {
            roots.Add(all);
        }

        var shared = new LibraryNode(LibraryNodeKind.TeamLibrary, TeamSection, null, string.Empty);
        foreach (var row in team ?? [])
        {
            if (ConnectionSearch.Matches(row.Connection, null, engineName(row.Connection.EngineId), words))
            {
                shared.Children.Add(new LibraryNode(LibraryNodeKind.TeamConnection, TeamSection, null, row.Name)
                {
                    TeamConnection = row,
                });
            }
        }

        if (shared.Children.Count > 0)
        {
            roots.Add(shared);
        }

        return roots;
    }

    // A search hiding one of these connections is cleared; the Connections section and each group holding one open.
    public static LibraryReveal Reveal(
        LibrarySnapshot snapshot,
        string? query,
        IEnumerable<string> collapsed,
        IReadOnlyCollection<Guid> ids,
        Func<string, string> engineName)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        ArgumentNullException.ThrowIfNull(collapsed);
        ArgumentNullException.ThrowIfNull(ids);
        ArgumentNullException.ThrowIfNull(engineName);
        var wanted = ids.ToHashSet();
        bool Wanted(LibraryNode node) =>
            node is { Kind: LibraryNodeKind.Connection, Id: { } id } && wanted.Contains(id);

        var search = query ?? string.Empty;
        var shown = Flatten(Build(snapshot, search, engineName)).Where(Wanted).Select(node => node.Id!.Value);
        if (!wanted.IsSubsetOf(shown))
        {
            search = string.Empty;
        }

        var open = new HashSet<string>(StringComparer.Ordinal);
        string? first = null;
        bool Open(LibraryNode node)
        {
            var holds = false;
            foreach (var child in node.Children)
            {
                if (Wanted(child))
                {
                    first ??= child.Key;
                    holds = true;
                }

                holds |= Open(child);
            }

            if (holds)
            {
                open.Add(node.Key);
            }

            return holds;
        }

        var roots = Build(snapshot, search, engineName);
        foreach (var section in roots.Where(root => root.Kind == LibraryNodeKind.AllConnections))
        {
            Open(section);
        }

        return new LibraryReveal(
            search,
            collapsed.Where(key => !open.Contains(key)).ToHashSet(StringComparer.Ordinal),
            first);
    }

    public static string? GroupPath(Guid? groupId, IReadOnlyDictionary<Guid, ConnectionGroup> groups)
    {
        ArgumentNullException.ThrowIfNull(groups);
        var names = new List<string>();
        var seen = new HashSet<Guid>();
        while (groupId is { } id && groups.TryGetValue(id, out var group) && seen.Add(id))
        {
            names.Insert(0, group.Name);
            groupId = group.ParentId;
        }

        return names.Count == 0 ? null : string.Join(" / ", names);
    }

    private static void AddSection(
        List<LibraryNode> roots,
        LibraryNodeKind kind,
        string section,
        IReadOnlyList<Guid> ids,
        Dictionary<Guid, SavedConnection> byId,
        Func<string, SavedConnection, LibraryNode> connectionNode)
    {
        var node = new LibraryNode(kind, section, null, string.Empty);
        foreach (var id in ids)
        {
            if (byId.TryGetValue(id, out var connection))
            {
                node.Children.Add(connectionNode(section, connection));
            }
        }

        if (node.Children.Count > 0)
        {
            roots.Add(node);
        }
    }

    private static IEnumerable<LibraryNode> Flatten(IEnumerable<LibraryNode> nodes) =>
        nodes.SelectMany(node => Flatten(node.Children).Prepend(node));
}

public static class ConnectionSearch
{
    public static IReadOnlyList<string> Words(string? query) =>
        string.IsNullOrWhiteSpace(query)
            ? []
            : query.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);

    // Every word must match a short label by subsequence or a path, host, user, or group path by substring.
    public static bool Matches(
        SavedConnection connection,
        string? groupPath,
        string engineName,
        IReadOnlyList<string> words,
        IEnumerable<string>? tags = null)
    {
        ArgumentNullException.ThrowIfNull(connection);
        ArgumentNullException.ThrowIfNull(words);
        // Hosts, file-backed database paths, usernames, and group paths stay substring-only to avoid false matches.
        string?[] fuzzyFields = [connection.Name, engineName, .. tags ?? []];
        string?[] substringFields = [connection.Host, connection.Database, connection.UserName, groupPath];
        return words.All(word =>
            fuzzyFields.Any(field => field is not null && MatchesFuzzy(word, field))
            || substringFields.Any(field =>
                field is not null && field.Contains(word, StringComparison.CurrentCultureIgnoreCase)));
    }

    private static bool MatchesFuzzy(string word, string candidate)
    {
        if (candidate.Contains(word, StringComparison.CurrentCultureIgnoreCase))
        {
            return true;
        }

        if (word.Length == 0 || candidate.Length == 0)
        {
            return false;
        }

        var needle = word.ToUpper(CultureInfo.CurrentCulture);
        var haystack = candidate.ToUpper(CultureInfo.CurrentCulture);
        var needleIndex = 0;
        foreach (var ch in haystack)
        {
            if (ch == needle[needleIndex])
            {
                needleIndex++;
                if (needleIndex == needle.Length)
                {
                    return true;
                }
            }
        }

        return false;
    }

    public static string Describe(SavedConnection connection, bool isFileEngine)
    {
        ArgumentNullException.ThrowIfNull(connection);
        if (isFileEngine)
        {
            return connection.Database;
        }

        var host = connection.Port > 0 ? $"{connection.Host}:{connection.Port}" : connection.Host;
        var user = string.IsNullOrEmpty(connection.UserName) ? host : $"{connection.UserName}@{host}";
        return string.IsNullOrEmpty(connection.Database) ? user : $"{user}/{connection.Database}";
    }
}
