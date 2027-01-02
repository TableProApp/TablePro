using TablePro.Interop;

namespace TablePro.App.Model;

// One table of a comparison with what the script does to it. Table is its name in the target, or the source's where the
// target has none.
public sealed record CompareRow(
    TableName Table,
    TableDiffEntry Diff,
    IReadOnlyList<SyncStep> Steps,
    SchemaSyncRefusal? Refusal)
{
    public bool LosesData => Steps.Any(step => step.Destructive.Count > 0);

    public bool IsSame => Diff.Status is TableDiffStatus.Identical;
}

public sealed record CompareSummary(int Different, int Dropped, int Refused, int Unreadable, bool LosesData);

public static class CompareRows
{
    // Whose read failed, which the core puts ahead of the error's own codes.
    public static UnreadableSide? FailedSide(CoreError failure)
    {
        ArgumentNullException.ThrowIfNull(failure);
        return failure.Codes is [var outermost, ..]
            ? outermost switch
            {
                "schema_diff.source" => UnreadableSide.Source,
                "schema_diff.target" => UnreadableSide.Target,
                _ => null,
            }
            : null;
    }

    // The steps and refusals name a table as the target does. Each side lists one schema, so the name alone tells them
    // apart, and a table only the source has is matched by it.
    public static IReadOnlyList<CompareRow> Of(SchemaComparison comparison)
    {
        ArgumentNullException.ThrowIfNull(comparison);
        var steps = comparison.Steps.ToLookup(step => step.Table.Name, StringComparer.Ordinal);
        var refusals = comparison.Refused
            .GroupBy(refused => refused.Table.Name, StringComparer.Ordinal)
            .ToDictionary(group => group.Key, group => group.First().Refusal, StringComparer.Ordinal);
        return
        [
            .. comparison.Tables
                .Select(diff => (Diff: diff, Table: diff.Target ?? diff.Source))
                .Where(entry => entry.Table is not null)
                .Select(entry => new CompareRow(
                    entry.Table!,
                    entry.Diff,
                    [.. steps[entry.Table!.Name]],
                    refusals.GetValueOrDefault(entry.Table.Name))),
        ];
    }

    public static CompareSummary Summarize(IReadOnlyList<CompareRow> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return new CompareSummary(
            rows.Count(row => !row.IsSame && row.Diff.Status is not TableDiffStatus.Unreadable),
            rows.Count(row => row.Steps.Any(step => step.Action == SyncAction.Drop)),
            rows.Count(row => row.Refusal is not null),
            rows.Count(row => row.Diff.Status is TableDiffStatus.Unreadable),
            rows.Any(row => row.LosesData));
    }

    // A connection compared with itself needs another schema on the other side.
    public static bool CanCompare(bool sameSession, string? sourceSchema, string? targetSchema) =>
        !sameSession || !string.Equals(sourceSchema, targetSchema, StringComparison.Ordinal);

    // The schema a side starts on: the connection's own, unless that is the one it would be compared with.
    public static SchemaEntry? FirstChoice(IReadOnlyList<SchemaEntry> schemas, string? taken)
    {
        ArgumentNullException.ThrowIfNull(schemas);
        var free = schemas.Where(schema => !string.Equals(schema.Name, taken, StringComparison.Ordinal)).ToList();
        return free.FirstOrDefault(schema => schema.IsDefault) ?? free.FirstOrDefault() ?? (schemas.Count > 0 ? schemas[0] : null);
    }
}
