using TablePro.Interop;

namespace TablePro.App.Model.QuickSwitcher;

// The header a group draws; the view words Recent and a kind section and shows a connection's name as is.
public abstract record PaletteGroupHeader
{
    public static PaletteGroupHeader None { get; } = new NoHeader();

    public static PaletteGroupHeader Recent { get; } = new RecentHeader();

    public static PaletteGroupHeader Section(PaletteItemKind kind) => new SectionHeader(kind);

    public sealed record NoHeader : PaletteGroupHeader;

    public sealed record RecentHeader : PaletteGroupHeader;

    public sealed record SectionHeader(PaletteItemKind Kind) : PaletteGroupHeader;
}

public sealed record PaletteGroup(string Id, PaletteGroupHeader Header, IReadOnlyList<PaletteItem> Items);

// The core's Open Quickly ranks the rows (core ADR 0095); this hands it the palette's rows and turns its answer back
// into them.
public static class PaletteRanker
{
    // A row of another connection borrows none of this one's recent picks.
    public static QuickOpenIndex Index(IReadOnlyList<PaletteItem> items, Guid connectionId)
    {
        ArgumentNullException.ThrowIfNull(items);
        return new QuickOpenIndex([.. items.Select(item => Row(item, connectionId))]);
    }

    // Recent, then for a scope narrower than All a section per kind; All shows only Recent, since nothing is typed.
    public static IReadOnlyList<PaletteGroup> EmptyQueryGroups(
        QuickOpenIndex index,
        IReadOnlyList<PaletteItem> items,
        PaletteScope scope,
        IReadOnlyList<string> recentKeys,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(index);
        ArgumentNullException.ThrowIfNull(items);
        ArgumentNullException.ThrowIfNull(recentKeys);
        return [.. index.Browse(Kinds(scope), recentKeys, cancellationToken).Select(group => group.Header switch
        {
            QuickOpenHeader.Section section => new PaletteGroup(
                $"kind-{Kind(section.Kind)}",
                PaletteGroupHeader.Section(Kind(section.Kind)),
                [.. group.Items.Select(at => items[at])]),
            _ => new PaletteGroup("recent", PaletteGroupHeader.Recent, [.. group.Items.Select(at => items[at])]),
        })];
    }

    // One results group, best first; only the rows shown carry the letters the search matched.
    public static IReadOnlyList<PaletteGroup> FilteredGroups(
        QuickOpenIndex index,
        IReadOnlyList<PaletteItem> items,
        string query,
        PaletteScope scope,
        IReadOnlyDictionary<string, double> frecencyScores,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(index);
        ArgumentNullException.ThrowIfNull(items);
        ArgumentNullException.ThrowIfNull(query);
        ArgumentNullException.ThrowIfNull(frecencyScores);
        var hits = index.Search(query, Kinds(scope), frecencyScores, cancellationToken);
        if (hits.Count == 0)
        {
            return [];
        }

        return [new PaletteGroup("results", PaletteGroupHeader.None, [.. hits.Select(hit => items[hit.Index] with { MatchedIndices = hit.Matched })])];
    }

    private static QuickOpenItem Row(PaletteItem item, Guid connectionId) => new(item.FrecencyKey, item.Name, Kind(item.Kind))
    {
        Subtitle = item.Subtitle,
        Keyword = item.Keyword,
        Body = item.Body,
        Location = item.SearchLocation,
        IsOpenInTab = item.IsOpenInTab,
        IsOutsideBrowsedSchema = item.IsOutsideBrowsedSchema,
        IsForeign = !item.Belongs(connectionId),
    };

    private static QuickOpenKind[]? Kinds(PaletteScope scope) =>
        scope.IncludedKinds() is { } kinds ? [.. kinds.Select(Kind)] : null;

    private static QuickOpenKind Kind(PaletteItemKind kind) => kind switch
    {
        PaletteItemKind.Table => QuickOpenKind.Table,
        PaletteItemKind.View => QuickOpenKind.View,
        PaletteItemKind.SystemTable => QuickOpenKind.SystemTable,
        PaletteItemKind.Database => QuickOpenKind.Database,
        PaletteItemKind.Schema => QuickOpenKind.Schema,
        PaletteItemKind.Procedure => QuickOpenKind.Procedure,
        PaletteItemKind.Function => QuickOpenKind.Function,
        PaletteItemKind.Trigger => QuickOpenKind.Trigger,
        PaletteItemKind.Type => QuickOpenKind.Type,
        PaletteItemKind.SavedQuery => QuickOpenKind.SavedQuery,
        PaletteItemKind.History => QuickOpenKind.History,
        PaletteItemKind.Connection => QuickOpenKind.Connection,
        _ => QuickOpenKind.Command,
    };

    private static PaletteItemKind Kind(QuickOpenKind kind) => kind switch
    {
        QuickOpenKind.Table => PaletteItemKind.Table,
        QuickOpenKind.View => PaletteItemKind.View,
        QuickOpenKind.SystemTable => PaletteItemKind.SystemTable,
        QuickOpenKind.Database => PaletteItemKind.Database,
        QuickOpenKind.Schema => PaletteItemKind.Schema,
        QuickOpenKind.Procedure => PaletteItemKind.Procedure,
        QuickOpenKind.Function => PaletteItemKind.Function,
        QuickOpenKind.Trigger => PaletteItemKind.Trigger,
        QuickOpenKind.Type => PaletteItemKind.Type,
        QuickOpenKind.SavedQuery => PaletteItemKind.SavedQuery,
        QuickOpenKind.History => PaletteItemKind.History,
        QuickOpenKind.Connection => PaletteItemKind.Connection,
        _ => PaletteItemKind.Command,
    };
}
