using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// What a palette row is, which weighs its rank and names its section; the core keeps the weights and the order.
public enum QuickOpenKind
{
    Table,
    View,
    SystemTable,
    Database,
    Schema,
    Procedure,
    Function,
    Trigger,
    Type,
    SavedQuery,
    History,
    Connection,
    Command,
}

// Key names the row across openings for the recent picks. Keyword matches as the name does, Subtitle and Body lower,
// and Body is never shown. Location is outermost first, for a schema.name search. A foreign row is another
// connection's, so it borrows none of this connection's recent picks.
public sealed record QuickOpenItem(string Key, string Name, QuickOpenKind Kind)
{
    public string Subtitle { get; init; } = string.Empty;

    public string? Keyword { get; init; }

    public string? Body { get; init; }

    public IReadOnlyList<string> Location { get; init; } = [];

    public bool IsOpenInTab { get; init; }

    public bool IsOutsideBrowsedSchema { get; init; }

    public bool IsForeign { get; init; }
}

// Index is the row's position in the items the index was built from; Matched the grapheme clusters of its name the
// search matched, empty when the match was elsewhere.
public sealed record QuickOpenHit(int Index, IReadOnlyList<int> Matched);

public abstract record QuickOpenHeader
{
    private QuickOpenHeader()
    {
    }

    public sealed record Recent : QuickOpenHeader
    {
        public static Recent Instance { get; } = new();
    }

    public sealed record Section(QuickOpenKind Kind) : QuickOpenHeader;
}

public sealed record QuickOpenGroup(QuickOpenHeader Header, IReadOnlyList<int> Items);

// The rows one palette opening offers, ranked by the core (core ADR 0095). Built once per item set; each search ranks
// on the calling thread, so a UI thread calls it from the pool.
public sealed class QuickOpenIndex : IDisposable
{
    private readonly Native.QuickOpenIndex _index;

    public QuickOpenIndex(IReadOnlyList<QuickOpenItem> items)
    {
        ArgumentNullException.ThrowIfNull(items);
        _index = new Native.QuickOpenIndex([.. items.Select(Item)]);
    }

    // The most rows a search or one browsed section lists.
    public static int MaxResults => checked((int)Native.CoreMethods.QuickOpenMaxResults());

    public int Count => checked((int)_index.Len());

    // The rows text matches among kinds (every kind for null), best first; frecency scores the recent picks by key.
    // Empty text lists every row by name.
    public IReadOnlyList<QuickOpenHit> Search(
        string text,
        IReadOnlyCollection<QuickOpenKind>? kinds,
        IReadOnlyDictionary<string, double> frecency,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(frecency);
        var scores = new Dictionary<string, double>(frecency, StringComparer.Ordinal);
        var hits = Cancellable(token => _index.Search(text, Kinds(kinds), scores, token), cancellationToken);
        return [.. hits.Select(hit => new QuickOpenHit(checked((int)hit.Index), [.. hit.Matched.Select(at => checked((int)at))]))];
    }

    // What shows before anything is typed: the recent keys, newest first, then for a narrower scope a section per kind.
    public IReadOnlyList<QuickOpenGroup> Browse(
        IReadOnlyCollection<QuickOpenKind>? kinds,
        IReadOnlyList<string> recent,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(recent);
        string[] keys = [.. recent];
        var groups = Cancellable(token => _index.Browse(Kinds(kinds), keys, token), cancellationToken);
        return [.. groups.Select(Group)];
    }

    public void Dispose() => _index.Dispose();

    private static T Cancellable<T>(Func<Native.CancelToken, T> call, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        using var token = new Native.CancelToken();
        using var registration = cancellationToken.UnsafeRegister(
            static state => ((Native.CancelToken)state!).Cancel(),
            token);
        try
        {
            return call(token);
        }
        catch (Native.CoreException.Failed failed)
        {
            throw new TableProException(Mapping.Error(failed.info));
        }
        catch (Native.CoreException)
        {
            throw new OperationCanceledException(cancellationToken);
        }
    }

    private static Native.QuickOpenKindTag[]? Kinds(IReadOnlyCollection<QuickOpenKind>? kinds) =>
        kinds is null ? null : [.. kinds.Select(Kind)];

    private static Native.QuickOpenItemArg Item(QuickOpenItem item) => new(
        item.Key,
        item.Name,
        Kind(item.Kind),
        item.Subtitle,
        item.Keyword,
        item.Body,
        [.. item.Location],
        item.IsOpenInTab,
        item.IsOutsideBrowsedSchema,
        item.IsForeign);

    private static QuickOpenGroup Group(Native.QuickOpenGroupInfo group) => new(
        group.Header switch
        {
            Native.QuickOpenHeaderTag.Section section => new QuickOpenHeader.Section(Kind(section.Kind)),
            _ => QuickOpenHeader.Recent.Instance,
        },
        [.. group.Items.Select(at => checked((int)at))]);

    private static Native.QuickOpenKindTag Kind(QuickOpenKind kind) => kind switch
    {
        QuickOpenKind.Table => Native.QuickOpenKindTag.Table,
        QuickOpenKind.View => Native.QuickOpenKindTag.View,
        QuickOpenKind.SystemTable => Native.QuickOpenKindTag.SystemTable,
        QuickOpenKind.Database => Native.QuickOpenKindTag.Database,
        QuickOpenKind.Schema => Native.QuickOpenKindTag.Schema,
        QuickOpenKind.Procedure => Native.QuickOpenKindTag.Procedure,
        QuickOpenKind.Function => Native.QuickOpenKindTag.Function,
        QuickOpenKind.Trigger => Native.QuickOpenKindTag.Trigger,
        QuickOpenKind.Type => Native.QuickOpenKindTag.Type,
        QuickOpenKind.SavedQuery => Native.QuickOpenKindTag.SavedQuery,
        QuickOpenKind.History => Native.QuickOpenKindTag.History,
        QuickOpenKind.Connection => Native.QuickOpenKindTag.Connection,
        _ => Native.QuickOpenKindTag.Command,
    };

    private static QuickOpenKind Kind(Native.QuickOpenKindTag kind) => kind switch
    {
        Native.QuickOpenKindTag.Table => QuickOpenKind.Table,
        Native.QuickOpenKindTag.View => QuickOpenKind.View,
        Native.QuickOpenKindTag.SystemTable => QuickOpenKind.SystemTable,
        Native.QuickOpenKindTag.Database => QuickOpenKind.Database,
        Native.QuickOpenKindTag.Schema => QuickOpenKind.Schema,
        Native.QuickOpenKindTag.Procedure => QuickOpenKind.Procedure,
        Native.QuickOpenKindTag.Function => QuickOpenKind.Function,
        Native.QuickOpenKindTag.Trigger => QuickOpenKind.Trigger,
        Native.QuickOpenKindTag.Type => QuickOpenKind.Type,
        Native.QuickOpenKindTag.SavedQuery => QuickOpenKind.SavedQuery,
        Native.QuickOpenKindTag.History => QuickOpenKind.History,
        Native.QuickOpenKindTag.Connection => QuickOpenKind.Connection,
        _ => QuickOpenKind.Command,
    };
}
