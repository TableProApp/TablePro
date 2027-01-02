using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum HighlightColor
{
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

public enum HighlightTarget
{
    Row,
    Cell,
}

// ColumnOccurrence picks among columns of one name, from 0; Value is null for IsNull and IsNotNull.
public sealed record HighlightRule(
    Guid Id,
    bool Enabled,
    string Column,
    int ColumnOccurrence,
    FilterOperator Operator,
    FilterValue? Value,
    bool CaseSensitive,
    HighlightColor Color,
    HighlightTarget Target)
{
    // Enabled, equal to an empty value, yellow, on the row, as the core starts a rule.
    public static HighlightRule New(string column)
    {
        ArgumentNullException.ThrowIfNull(column);
        return Mapping.Rule(CoreCall.Run(() => Native.CoreMethods.HighlightRuleNew(column)));
    }

    // The condition has the values it needs, so the rule can colour anything.
    public bool IsValid => CoreCall.Run(() => Native.CoreMethods.HighlightRuleIsValid(Mapping.Rule(this)));

    // Records compare a list value by reference, so two rules typed alike compare by their parts here.
    public bool SameAs(HighlightRule? other) =>
        other is not null && Id == other.Id && Enabled == other.Enabled && Column == other.Column
        && ColumnOccurrence == other.ColumnOccurrence && Operator == other.Operator
        && SameValue(Value, other.Value) && CaseSensitive == other.CaseSensitive && Color == other.Color
        && Target == other.Target;

    public static bool SameRules(IReadOnlyList<HighlightRule> first, IReadOnlyList<HighlightRule> second)
    {
        ArgumentNullException.ThrowIfNull(first);
        ArgumentNullException.ThrowIfNull(second);
        return first.Count == second.Count && first.Zip(second).All(pair => pair.First.SameAs(pair.Second));
    }

    private static bool SameValue(FilterValue? first, FilterValue? second) => (first, second) switch
    {
        (FilterValue.List a, FilterValue.List b) => a.Values.SequenceEqual(b.Values),
        _ => Equals(first, second),
    };
}

// A row's highlight: its row rule's colour, and the cells their own rules colour, which win over it.
public sealed record RowTint(long Row, HighlightColor? Color, IReadOnlyList<CellTint> Cells);

// Column is the set's.
public readonly record struct CellTint(int Column, HighlightColor Color);

// A set's rules, compiled against its columns and matched against the whole values it holds with the pending edits
// laid over them.
public sealed class GridHighlighter : IDisposable
{
    private readonly Native.GridHighlighter _highlighter;

    internal GridHighlighter(Native.GridHighlighter highlighter)
    {
        _highlighter = highlighter;
        IsEmpty = highlighter.IsEmpty();
    }

    // No rule can colour a row of the set.
    public bool IsEmpty { get; }

    // The edits the grid draws now, which the rules read in place of the stored values.
    public void SetOverlay(PendingOverlay overlay)
    {
        ArgumentNullException.ThrowIfNull(overlay);
        var native = Mapping.Overlay(overlay);
        CoreCall.Run(() => _highlighter.SetOverlay(native));
    }

    // The rows from first that a rule colours; new rows follow the data rows.
    public IReadOnlyList<RowTint> ReadRows(long first, long count)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(first);
        ArgumentOutOfRangeException.ThrowIfNegative(count);
        if (IsEmpty)
        {
            return [];
        }
        var rows = CoreCall.Run(() => _highlighter.Rows((ulong)first, (ulong)count));
        return [.. rows.Select(row => new RowTint(
            checked((long)row.Row),
            row.Color is { } color ? Mapping.Color(color) : null,
            [.. row.Cells.Select(cell => new CellTint(checked((int)cell.Column), Mapping.Color(cell.Color)))]))];
    }

    public void Dispose() => _highlighter.Dispose();
}

// Each table's highlight rules in one file on this device, the document the Linux app keeps (core ADR 0094). A scope
// is the app's key for a connection and database. A change writes the file whole; one a newer TablePro wrote is never
// written over, and the rules stay in memory.
public sealed class HighlightRuleFile : IDisposable
{
    private readonly Native.HighlightRuleStore _store;

    private HighlightRuleFile(Native.HighlightRuleStore store) => _store = store;

    public static HighlightRuleFile Open(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        return new HighlightRuleFile(CoreCall.Run(() => Native.HighlightRuleStore.Open(path)));
    }

    public bool IsProtected => _store.IsProtected();

    public IReadOnlyList<HighlightRule> Rules(string scope, string? schema, string table)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        return [.. CoreCall.Run(() => _store.Rules(scope, schema, table)).Select(Mapping.Rule)];
    }

    // No rules forgets the table. A write that failed throws, with the rules kept in memory.
    public void SetRules(string scope, string? schema, string table, IReadOnlyList<HighlightRule> rules)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(rules);
        Native.HighlightRuleRecord[] records = [.. rules.Select(Mapping.Rule)];
        CoreCall.Run(() => _store.SetRules(scope, schema, table, records));
    }

    // Every scope that starts with prefix, as for a deleted connection or a dropped database.
    public void ForgetScopes(string prefix)
    {
        ArgumentNullException.ThrowIfNull(prefix);
        CoreCall.Run(() => _store.ForgetScopes(prefix));
    }

    public IReadOnlyList<string> Scopes() => CoreCall.Run(() => _store.Scopes());

    // For a connection that goes on under another key: what the scopes that start with from hold goes under to, and
    // stays under from too when keep says so.
    public void CarryScopes(string from, string to, bool keep)
    {
        ArgumentNullException.ThrowIfNull(from);
        ArgumentNullException.ThrowIfNull(to);
        CoreCall.Run(() => _store.CarryScopes(from, to, keep));
    }

    public void ForgetSchema(string scope, string? schema)
    {
        ArgumentNullException.ThrowIfNull(scope);
        CoreCall.Run(() => _store.ForgetSchema(scope, schema));
    }

    // The schemas holding rules in a scope; null for tables named with no schema.
    public IReadOnlyList<string?> Schemas(string scope)
    {
        ArgumentNullException.ThrowIfNull(scope);
        return CoreCall.Run(() => _store.Schemas(scope));
    }

    public void Dispose() => _store.Dispose();
}
