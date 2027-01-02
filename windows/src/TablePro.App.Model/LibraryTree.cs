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
    Vault,
    TeamConnection,
    TeamNotice,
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

    public TeamVaultRow? Vault { get; init; }

    // Why a team's connections are missing here, or wait.
    public TeamNoticeRow? TeamNotice { get; init; }

    public IReadOnlyList<ConnectionTag> Tags { get; init; } = [];

    public List<LibraryNode> Children { get; } = [];

    public string Key => this switch
    {
        { TeamConnection: { } row } => $"{Section}/{Kind}/{row.Team}/{row.Id}",
        { TeamNotice: { } notice } => $"{Section}/{Kind}/{notice.Team}",
        { Vault: { } vault } => $"{Section}/{Kind}/{vault.Id}",
        _ => $"{Section}/{Kind}/{Id}",
    };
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
    // groups holding a match. Words nothing contains are read as abbreviations: Enter opens the first match, so a looser
    // one never stands beside a connection that contains them. Notices say why a team lists nothing, search aside. Vaults
    // are given once a team has several: each then has its own section, also while it is empty.
    public static IReadOnlyList<LibraryNode> Build(
        LibrarySnapshot snapshot,
        string? query,
        Func<string, string> engineName,
        IReadOnlyList<TeamConnectionRow>? team = null,
        IReadOnlyList<TeamNoticeRow>? notices = null,
        IReadOnlyList<TeamVaultRow>? vaults = null)
    {
        ArgumentNullException.ThrowIfNull(engineName);
        return Build(snapshot, query, (id, _) => engineName(id), team, notices, vaults);
    }

    public static IReadOnlyList<LibraryNode> Build(
        LibrarySnapshot snapshot,
        string? query,
        Func<string, string?, string> engineName,
        IReadOnlyList<TeamConnectionRow>? team = null,
        IReadOnlyList<TeamNoticeRow>? notices = null,
        IReadOnlyList<TeamVaultRow>? vaults = null)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        ArgumentNullException.ThrowIfNull(engineName);
        var words = ConnectionSearch.Words(query);
        var roots = Build(snapshot, words, engineName, team, words.Count == 0 ? notices : null, vaults, abbreviated: false);
        return roots.Count > 0 || words.Count == 0
            ? roots
            : Build(snapshot, words, engineName, team, null, vaults, abbreviated: true);
    }

    private static List<LibraryNode> Build(
        LibrarySnapshot snapshot,
        IReadOnlyList<string> words,
        Func<string, string?, string> engineName,
        IReadOnlyList<TeamConnectionRow>? team,
        IReadOnlyList<TeamNoticeRow>? notices,
        IReadOnlyList<TeamVaultRow>? vaults,
        bool abbreviated)
    {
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
                engineName(connection.EngineId, connection.RecordedType),
                words,
                TagsOf(connection).Select(tag => tag.Name),
                abbreviated);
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

        IEnumerable<LibraryNode> Shared(string? vault) =>
        [
            .. (notices ?? []).Where(notice => vault is null || notice.Team == vault).Select(notice =>
                new LibraryNode(LibraryNodeKind.TeamNotice, TeamSection, null, notice.TeamName ?? string.Empty)
                {
                    TeamNotice = notice,
                }),
            .. (team ?? [])
                .Where(row => (vault is null || row.Team == vault) && ConnectionSearch.Matches(
                    row.Connection,
                    null,
                    engineName(row.Connection.EngineId, row.Connection.RecordedType),
                    words,
                    abbreviated: abbreviated))
                .Select(row => new LibraryNode(LibraryNodeKind.TeamConnection, TeamSection, null, row.Name)
                {
                    TeamConnection = row,
                }),
        ];

        LibraryNode[] sections = vaults is { Count: > 0 }
            ? [.. vaults.Select(vault => new LibraryNode(LibraryNodeKind.Vault, TeamSection, null, vault.Title) { Vault = vault })]
            : [new LibraryNode(LibraryNodeKind.TeamLibrary, TeamSection, null, string.Empty)];
        foreach (var section in sections)
        {
            section.Children.AddRange(Shared(section.Vault?.Id));
            if (section.Children.Count > 0 || (section.Vault is not null && words.Count == 0))
            {
                roots.Add(section);
            }
        }

        return roots;
    }

    // A search hiding one of these connections is cleared; the Connections section and each group holding one open. The
    // team's copies count too: one that contains the words hides a connection that only abbreviates to them.
    public static LibraryReveal Reveal(
        LibrarySnapshot snapshot,
        string? query,
        IEnumerable<string> collapsed,
        IReadOnlyCollection<Guid> ids,
        Func<string, string> engineName,
        IReadOnlyList<TeamConnectionRow>? team = null)
    {
        ArgumentNullException.ThrowIfNull(engineName);
        return Reveal(snapshot, query, collapsed, ids, (id, _) => engineName(id), team);
    }

    public static LibraryReveal Reveal(
        LibrarySnapshot snapshot,
        string? query,
        IEnumerable<string> collapsed,
        IReadOnlyCollection<Guid> ids,
        Func<string, string?, string> engineName,
        IReadOnlyList<TeamConnectionRow>? team = null)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        ArgumentNullException.ThrowIfNull(collapsed);
        ArgumentNullException.ThrowIfNull(ids);
        ArgumentNullException.ThrowIfNull(engineName);
        var wanted = ids.ToHashSet();
        bool Wanted(LibraryNode node) =>
            node is { Kind: LibraryNodeKind.Connection, Id: { } id } && wanted.Contains(id);

        var search = query ?? string.Empty;
        var shown = Flatten(Build(snapshot, search, engineName, team)).Where(Wanted).Select(node => node.Id!.Value);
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

        var roots = Build(snapshot, search, engineName, team);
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

    // Every word has to appear in one of the fields, in any case, as the Linux and macOS searches match. An abbreviation
    // is looked for only in short labels: in a host or a path, a few letters in order turn up by accident.
    public static bool Matches(
        SavedConnection connection,
        string? groupPath,
        string engineName,
        IReadOnlyList<string> words,
        IEnumerable<string>? tags = null,
        bool abbreviated = false)
    {
        ArgumentNullException.ThrowIfNull(connection);
        ArgumentNullException.ThrowIfNull(words);
        string[] labels = [connection.Name, engineName, .. tags ?? []];
        string?[] fields = [.. labels, connection.Host, connection.Database, connection.UserName, groupPath];
        return words.All(word =>
            fields.Any(field => field is not null && field.Contains(word, StringComparison.CurrentCultureIgnoreCase))
            || (abbreviated && labels.Any(label => Abbreviates(word, label))));
    }

    // The first letter starts a word of the name and the rest follow in order: "pdb" for Production DB, "ch" for
    // ClickHouse.
    private static bool Abbreviates(string word, string name)
    {
        var matched = 0;
        for (var at = 0; at < name.Length && matched < word.Length; at++)
        {
            if ((matched > 0 || StartsWord(name, at)) && Fold(name[at]) == Fold(word[matched]))
            {
                matched++;
            }
        }

        return matched > 0 && matched == word.Length;
    }

    private static bool StartsWord(string name, int at) =>
        char.IsLetterOrDigit(name[at])
        && (at == 0
            || !char.IsLetterOrDigit(name[at - 1])
            || (char.IsLower(name[at - 1]) && char.IsUpper(name[at])));

    private static char Fold(char letter) => char.ToUpper(letter, CultureInfo.CurrentCulture);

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
