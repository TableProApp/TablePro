using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

public sealed record QueryPlanContext(
    string Statement,
    string DatabaseName,
    string? SchemaName,
    PlanVariantKey VariantKey,
    string Format,
    TimeSpan ExecutionTime,
    string? StoredSnapshotId,
    bool SaveSkipped = false);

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

public enum PlanComparisonEmptyReason
{
    NoEarlierRuns,
    NotSaved,
}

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

    public static IReadOnlyList<PlanDiffLine> DiffLines(IReadOnlyList<string> baseline, IReadOnlyList<string> current)
    {
        ArgumentNullException.ThrowIfNull(baseline);
        ArgumentNullException.ThrowIfNull(current);

        // Cap DP memory on very long unparseable plans.
        const int MaxCells = 500_000;
        var rows = baseline.Count;
        var cols = current.Count;
        if ((long)rows * cols > MaxCells)
        {
            return DiffLinesPrefix(baseline, current);
        }

        var width = cols + 1;
        var table = new int[(rows + 1) * width];
        for (var r = rows - 1; r >= 0; r--)
        {
            for (var c = cols - 1; c >= 0; c--)
            {
                table[(r * width) + c] = string.Equals(baseline[r], current[c], StringComparison.Ordinal)
                    ? table[((r + 1) * width) + (c + 1)] + 1
                    : Math.Max(table[((r + 1) * width) + c], table[(r * width) + (c + 1)]);
            }
        }

        var result = new List<PlanDiffLine>(Math.Max(rows, cols));
        int bi = 0, ci = 0;
        while (bi < rows && ci < cols)
        {
            if (string.Equals(baseline[bi], current[ci], StringComparison.Ordinal))
            {
                result.Add(new PlanDiffLine(PlanDiffLineKind.Unchanged, baseline[bi]));
                bi++;
                ci++;
            }
            else if (table[((bi + 1) * width) + ci] >= table[(bi * width) + (ci + 1)])
            {
                result.Add(new PlanDiffLine(PlanDiffLineKind.Removed, baseline[bi]));
                bi++;
            }
            else
            {
                result.Add(new PlanDiffLine(PlanDiffLineKind.Added, current[ci]));
                ci++;
            }
        }

        for (; bi < rows; bi++)
        {
            result.Add(new PlanDiffLine(PlanDiffLineKind.Removed, baseline[bi]));
        }

        for (; ci < cols; ci++)
        {
            result.Add(new PlanDiffLine(PlanDiffLineKind.Added, current[ci]));
        }

        return result;
    }

    public static string FormatValue(PlanFieldValue? value, PlanUnit? unit, CultureInfo? culture = null)
    {
        if (value is null)
        {
            return "-";
        }

        var format = culture ?? CultureInfo.CurrentCulture;
        return value switch
        {
            PlanFieldValue.Text text => text.Value,
            PlanFieldValue.Number number => FormatNumber(number.Value, unit, format),
            _ => "-",
        };
    }

    public static string? FormatDelta(PlanFieldChange change, CultureInfo? culture = null)
    {
        ArgumentNullException.ThrowIfNull(change);
        if (!change.HasChange || change.Delta is not { } delta || !double.IsFinite(delta))
        {
            return null;
        }

        var format = culture ?? CultureInfo.CurrentCulture;
        var sign = delta > 0 ? "+" : string.Empty;
        var core = sign + FormatNumber(delta, change.Unit, format);
        if (change.Ratio is { } ratio && double.IsFinite(ratio) && Math.Abs(ratio - 1.0) >= 0.005)
        {
            return string.Create(format, $"{core} ({ratio:0.0#}x)");
        }

        return core;
    }

    public static string FormatRatio(double ratio, CultureInfo? culture = null) =>
        ratio.ToString("0.0#", culture ?? CultureInfo.CurrentCulture) + "x";

    public static string FormatBaselineLabel(
        PlanSnapshotSummary summary,
        string? pinnedLabel = null,
        CultureInfo? culture = null)
    {
        ArgumentNullException.ThrowIfNull(summary);
        var format = culture ?? CultureInfo.CurrentCulture;
        var local = summary.CapturedAt.ToLocalTime().ToString("g", format);
        var ms = summary.ExecutionTime.TotalMilliseconds;
        var prefix = summary.IsPinned && !string.IsNullOrEmpty(pinnedLabel) ? pinnedLabel + " " : string.Empty;
        return string.Create(format, $"{prefix}{local} ({ms:0.#} ms)");
    }

    private static List<PlanDiffLine> DiffLinesPrefix(IReadOnlyList<string> baseline, IReadOnlyList<string> current)
    {
        var shared = 0;
        while (shared < baseline.Count
            && shared < current.Count
            && string.Equals(baseline[shared], current[shared], StringComparison.Ordinal))
        {
            shared++;
        }

        var result = new List<PlanDiffLine>(baseline.Count + current.Count - shared);
        for (var i = 0; i < shared; i++)
        {
            result.Add(new PlanDiffLine(PlanDiffLineKind.Unchanged, baseline[i]));
        }

        for (var i = shared; i < baseline.Count; i++)
        {
            result.Add(new PlanDiffLine(PlanDiffLineKind.Removed, baseline[i]));
        }

        for (var i = shared; i < current.Count; i++)
        {
            result.Add(new PlanDiffLine(PlanDiffLineKind.Added, current[i]));
        }

        return result;
    }

    private static string FormatNumber(double value, PlanUnit? unit, CultureInfo culture) => unit switch
    {
        PlanUnit.Cost => value.ToString("#,##0.##", culture),
        PlanUnit.Count => value.ToString("#,##0", culture),
        PlanUnit.Milliseconds => value.ToString("#,##0.##", culture) + " ms",
        PlanUnit.Bytes => value.ToString("#,##0", culture) + " B",
        _ => value.ToString("#,##0.##", culture),
    };
}
