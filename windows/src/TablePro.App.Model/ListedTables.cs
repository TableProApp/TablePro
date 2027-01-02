using TablePro.Interop;

namespace TablePro.App.Model;

// What each schema listed right before a drop ran. A drop can take tables it doesn't name, such as a partitioned
// table's partitions, and only what this list holds and the next one lacks went with it. A table that was missing
// before, as one renamed from a query tab, keeps what it has.
public sealed class ListedTables
{
    private readonly Dictionary<string, HashSet<string>> _schemas = new(StringComparer.Ordinal);

    public void Add(string? schema, IEnumerable<string> names)
    {
        ArgumentNullException.ThrowIfNull(names);
        _schemas[schema ?? string.Empty] = names.ToHashSet(StringComparer.Ordinal);
    }

    // None for a schema that could not be read before.
    public IReadOnlyList<TableName> Gone(string? schema, IEnumerable<string> now)
    {
        ArgumentNullException.ThrowIfNull(now);
        return _schemas.TryGetValue(schema ?? string.Empty, out var before)
            ? [.. before.Except(now, StringComparer.Ordinal).Select(name => new TableName(schema, name))]
            : [];
    }
}
