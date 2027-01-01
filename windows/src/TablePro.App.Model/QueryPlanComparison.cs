using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum PlanSaveOutcome
{
    Saved,

    // Too large, or its text can hold a secret.
    Withheld,

    // A file opened without saving it gets another id each time, so no later plan would find this one.
    ConnectionNotSaved,
    Failed,
}

public sealed record PlanSave(PlanSaveOutcome Outcome, string? Id = null, QueryHistory? History = null);

// RawText is the plan as the engine sent it: a text box reads its line breaks back as CR, which the parsers don't split on.
// Saved ends without failing, and a comparison waits for it, so a plan is never compared with itself.
public sealed record QueryPlanContext(
    string Statement,
    string DatabaseName,
    string VariantId,
    string Format,
    string RawText,
    Task<PlanSave> Saved);

public abstract record PlanComparisonContent
{
    private PlanComparisonContent()
    {
    }

    public sealed record Diff(QueryPlanDiff Value) : PlanComparisonContent;

    public sealed record RawText(IReadOnlyList<PlanDiffLine> Lines, bool Truncated) : PlanComparisonContent;
}

public enum PlanDiffLineKind
{
    Unchanged,
    Removed,
    Added,
}

public sealed record PlanDiffLine(PlanDiffLineKind Kind, string Text);

public static class QueryPlanComparison
{
    public const int MaximumComparedLines = 2_000;
    public const int BaselineListLimit = 50;

    public static PlanComparisonContent Compare(string format, string baselineRaw, string currentRaw)
    {
        ArgumentNullException.ThrowIfNull(format);
        ArgumentNullException.ThrowIfNull(baselineRaw);
        ArgumentNullException.ThrowIfNull(currentRaw);

        if (QueryPlans.Compare(format, baselineRaw, currentRaw) is { } diff)
        {
            return new PlanComparisonContent.Diff(diff);
        }

        var (before, beforeCut) = BoundedLines(baselineRaw);
        var (after, afterCut) = BoundedLines(currentRaw);
        return new PlanComparisonContent.RawText(DiffLines(before, after), beforeCut || afterCut);
    }

    public static (IReadOnlyList<string> Lines, bool Truncated) BoundedLines(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var normalized = text.Replace("\r\n", "\n", StringComparison.Ordinal).Replace('\r', '\n');
        var lines = normalized.Length == 0 ? [] : normalized.Split('\n');
        if (lines.Length <= MaximumComparedLines)
        {
            return (lines, false);
        }

        return (lines[..MaximumComparedLines], true);
    }

    // The lines both share at the start and the end are set aside first, so a small change in a long plan stays small.
    public static IReadOnlyList<PlanDiffLine> DiffLines(IReadOnlyList<string> baseline, IReadOnlyList<string> current)
    {
        ArgumentNullException.ThrowIfNull(baseline);
        ArgumentNullException.ThrowIfNull(current);
        var shorter = Math.Min(baseline.Count, current.Count);
        var start = 0;
        while (start < shorter && Same(baseline[start], current[start]))
        {
            start++;
        }

        var end = 0;
        while (end < shorter - start && Same(baseline[^(end + 1)], current[^(end + 1)]))
        {
            end++;
        }

        var result = new List<PlanDiffLine>(Math.Max(baseline.Count, current.Count));
        result.AddRange(baseline.Take(start).Select(Unchanged));
        AddChanges(
            [.. baseline.Skip(start).Take(baseline.Count - start - end)],
            [.. current.Skip(start).Take(current.Count - start - end)],
            result);
        result.AddRange(baseline.Skip(baseline.Count - end).Select(Unchanged));
        return result;
    }

    public static string Number(double value, PlanUnit? unit, CultureInfo? culture = null) =>
        value.ToString(unit is PlanUnit.Count or PlanUnit.Bytes ? "#,##0" : "#,##0.##", culture ?? CultureInfo.CurrentCulture);

    public static string Ratio(double ratio, CultureInfo? culture = null) =>
        ratio.ToString("0.0#", culture ?? CultureInfo.CurrentCulture);

    // The difference to show, null where there is none or it has no number.
    public static double? Delta(PlanFieldChange change)
    {
        ArgumentNullException.ThrowIfNull(change);
        return change is { HasChange: true, Delta: { } delta } && double.IsFinite(delta) ? delta : null;
    }

    // Null where the ratio would read as 1.0.
    public static double? RatioToShow(PlanFieldChange change)
    {
        ArgumentNullException.ThrowIfNull(change);
        return change.Ratio is { } ratio && double.IsFinite(ratio) && Math.Abs(ratio - 1.0) >= 0.005 ? ratio : null;
    }

    public static IReadOnlyList<PlanSnapshotSummary> WithPin(IReadOnlyList<PlanSnapshotSummary> plans, string id, bool pinned)
    {
        ArgumentNullException.ThrowIfNull(plans);
        return
        [
            .. plans
                .Select(plan => plan.Id == id ? plan with { IsPinned = pinned } : plan)
                .OrderByDescending(plan => plan.IsPinned)
                .ThenByDescending(plan => plan.CapturedAt),
        ];
    }

    private static void AddChanges(string[] baseline, string[] current, List<PlanDiffLine> result)
    {
        // BoundedLines keeps the table at 2,000 by 2,000.
        var width = current.Length + 1;
        var table = new int[(baseline.Length + 1) * width];
        for (var r = baseline.Length - 1; r >= 0; r--)
        {
            for (var c = current.Length - 1; c >= 0; c--)
            {
                table[(r * width) + c] = Same(baseline[r], current[c])
                    ? table[((r + 1) * width) + c + 1] + 1
                    : Math.Max(table[((r + 1) * width) + c], table[(r * width) + c + 1]);
            }
        }

        int old = 0, now = 0;
        while (old < baseline.Length && now < current.Length)
        {
            if (Same(baseline[old], current[now]))
            {
                result.Add(Unchanged(baseline[old]));
                old++;
                now++;
            }
            else if (table[((old + 1) * width) + now] >= table[(old * width) + now + 1])
            {
                result.Add(new PlanDiffLine(PlanDiffLineKind.Removed, baseline[old++]));
            }
            else
            {
                result.Add(new PlanDiffLine(PlanDiffLineKind.Added, current[now++]));
            }
        }

        result.AddRange(baseline[old..].Select(line => new PlanDiffLine(PlanDiffLineKind.Removed, line)));
        result.AddRange(current[now..].Select(line => new PlanDiffLine(PlanDiffLineKind.Added, line)));
    }

    private static PlanDiffLine Unchanged(string line) => new(PlanDiffLineKind.Unchanged, line);

    private static bool Same(string left, string right) => string.Equals(left, right, StringComparison.Ordinal);
}
