using System.Text;
using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// One EXPLAIN option an engine offers, in menu order.
public sealed record ExplainVariant(
    string Id,
    string Label,
    string SqlPrefix,
    string Format,
    bool IsSqlPrefix,
    bool RunsStatement);

// An index the engine's plan says would help, and the statement that creates it.
public sealed record QueryPlanMissingIndex(double? Impact, string CreateStatement);

// One node of a parsed plan tree. CostFraction is the node's share of the plan's total work, null when no cost was
// reported anywhere, which is not a share of zero.
public sealed record QueryPlanNode(
    string Operation,
    string? Relation,
    string? Schema,
    string? Alias,
    double? EstimatedStartupCost,
    double? EstimatedTotalCost,
    long? EstimatedRows,
    long? EstimatedWidth,
    double? ActualStartupTime,
    double? ActualTotalTime,
    long? ActualRows,
    long? ActualLoops,
    double? CostFraction,
    IReadOnlyDictionary<string, string> Properties,
    IReadOnlyList<string> Warnings,
    long? ReportedTotalActualRows,
    IReadOnlyList<QueryPlanMissingIndex> MissingIndexes,
    IReadOnlyList<QueryPlanNode> Children);

// A parsed EXPLAIN plan. RawText is the engine's output, shown in the plan view's Raw mode.
public sealed record QueryPlan(
    QueryPlanNode Root,
    double? PlanningTime,
    double? ExecutionTime,
    string RawText);

public enum PlanUnit
{
    Cost,
    Count,
    Milliseconds,
    Bytes,
}

public enum PlanNodeMetric
{
    EstimatedStartupCost,
    EstimatedTotalCost,
    EstimatedRows,
    EstimatedWidth,
    ActualStartupTime,
    ActualTotalTime,
    ActualRows,
    ActualLoops,
}

public enum PlanSummaryMetric
{
    TotalCost,
    EstimatedRows,
    PlanningTime,
    ExecutionTime,
    NodeCount,
}

public abstract record PlanField
{
    private PlanField()
    {
    }

    public sealed record Summary(PlanSummaryMetric Value) : PlanField;

    public sealed record Metric(PlanNodeMetric Value) : PlanField;

    public sealed record NamedProperty(string Key) : PlanField;
}

public abstract record PlanFieldValue
{
    private PlanFieldValue()
    {
    }

    public sealed record Number(double Value) : PlanFieldValue;

    public sealed record Text(string Value) : PlanFieldValue;
}

public sealed record PlanFieldChange(
    PlanField Field,
    PlanUnit? Unit,
    PlanFieldValue? Before,
    PlanFieldValue? After,
    double? Delta,
    double? Ratio,
    bool HasChange);

public enum PlanNodeChangeKind
{
    Added,
    Removed,
    Changed,
}

public sealed record PlanNodeChange(
    PlanNodeChangeKind Kind,
    string Path,
    string Operation,
    string? Relation,
    string? Schema,
    string? Alias,
    IReadOnlyList<PlanFieldChange> FieldChanges);

public abstract record PlanVerdict
{
    private PlanVerdict()
    {
    }

    public sealed record Slower(double Ratio) : PlanVerdict;

    public sealed record Faster(double Ratio) : PlanVerdict;

    public sealed record ShapeChanged : PlanVerdict
    {
        public static ShapeChanged Instance { get; } = new();
    }

    public sealed record ValuesChanged : PlanVerdict
    {
        public static ValuesChanged Instance { get; } = new();
    }

    public sealed record Unchanged : PlanVerdict
    {
        public static Unchanged Instance { get; } = new();
    }
}

public sealed record QueryPlanDiff(
    PlanVerdict Verdict,
    IReadOnlyList<PlanFieldChange> Summary,
    IReadOnlyList<PlanNodeChange> NodeChanges,
    bool HasChanges);

// The result of running an EXPLAIN variant.
public abstract record ExplainOutcome
{
    private ExplainOutcome()
    {
    }

    // The variant ran and its output parsed into a tree.
    public sealed record Parsed(QueryPlan Plan) : ExplainOutcome;

    // The variant ran but the format has no parser or the output did not parse; the view shows RawText alone.
    public sealed record RawText(string Text) : ExplainOutcome;

    // The server refused the EXPLAIN statement.
    public sealed record Failed(CoreError Error) : ExplainOutcome;

    public sealed record TimedOut(bool ServerCancelled) : ExplainOutcome;
}

// The query-plan boundary: running one of DatabaseSession.ExplainVariants into a parsed plan.
public static class QueryPlans
{
    // Parse an engine's EXPLAIN output, keyed by the variant's format. Null when the format has no parser or the text
    // does not parse, so the caller shows the raw text instead.
    public static QueryPlan? Parse(string format, string rawText)
    {
        ArgumentNullException.ThrowIfNull(format);
        ArgumentNullException.ThrowIfNull(rawText);
        return Native.CoreMethods.ParseQueryPlan(format, rawText) is { } plan ? Plan(plan) : null;
    }

    // Compare two plans from raw text using the shared core diff. Null when either text fails to parse for format.
    public static QueryPlanDiff? Compare(string format, string baselineRaw, string currentRaw)
    {
        ArgumentNullException.ThrowIfNull(format);
        ArgumentNullException.ThrowIfNull(baselineRaw);
        ArgumentNullException.ThrowIfNull(currentRaw);
        return Native.CoreMethods.CompareQueryPlans(format, baselineRaw, currentRaw) is { } diff ? Diff(diff) : null;
    }

    // The caller gates the variant with DatabaseSession.GateExplain first, since some run the statement.
    public static async Task<ExplainOutcome> ExplainAsync(
        QueryEditor editor,
        ExplainVariant variant,
        string statement,
        QueryOptions? options = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(editor);
        ArgumentNullException.ThrowIfNull(variant);
        ArgumentNullException.ThrowIfNull(statement);
        using var run = editor.Explain(variant.Id, statement, options, cancellationToken);
        var outcome = await run.Completion.ConfigureAwait(false);
        switch (outcome)
        {
            case QueryOutcome.Completed:
                break;
            case QueryOutcome.Failed failed:
                return new ExplainOutcome.Failed(failed.Error);
            case QueryOutcome.TimedOut timedOut:
                return new ExplainOutcome.TimedOut(timedOut.ServerCancelled);
            default:
                throw new OperationCanceledException(cancellationToken);
        }

        var text = CollectText(run);
        return Parse(variant.Format, text) is { } plan ? new ExplainOutcome.Parsed(plan) : new ExplainOutcome.RawText(text);
    }

    // The set's rows as text, cells tab-joined and rows newline-joined: the shape every parser reads (one JSON cell for
    // Postgres and MySQL, id/parent/notused/detail columns for SQLite, one showplan document per row for SQL Server).
    private static string CollectText(QueryRun run)
    {
        using var set = run.GetResultSet(0);
        if (set is null)
        {
            return string.Empty;
        }

        var columnCount = set.GetColumns().Count;
        var builder = new StringBuilder();
        for (var row = 0L; row < set.RowCount; row++)
        {
            if (row > 0)
            {
                builder.Append('\n');
            }

            for (var column = 0; column < columnCount; column++)
            {
                if (column > 0)
                {
                    builder.Append('\t');
                }

                builder.Append(set.GetCellText(row, column));
            }
        }

        return builder.ToString();
    }

    internal static ExplainVariant Variant(Native.ExplainVariantInfo variant) =>
        new(variant.Id, variant.Label, variant.SqlPrefix, variant.Format, variant.IsSqlPrefix, variant.RunsStatement);

    private static QueryPlan Plan(Native.QueryPlanInfo plan) =>
        new(Node(plan.Root), plan.PlanningTime, plan.ExecutionTime, plan.RawText);

    private static QueryPlanNode Node(Native.QueryPlanNodeInfo node) => new(
        node.Operation,
        node.Relation,
        node.Schema,
        node.Alias,
        node.EstimatedStartupCost,
        node.EstimatedTotalCost,
        node.EstimatedRows,
        node.EstimatedWidth,
        node.ActualStartupTime,
        node.ActualTotalTime,
        node.ActualRows,
        node.ActualLoops,
        node.CostFraction,
        new Dictionary<string, string>(node.Properties),
        node.Warnings,
        node.ReportedTotalActualRows,
        [.. node.MissingIndexes.Select(MissingIndex)],
        [.. node.Children.Select(Node)]);

    private static QueryPlanMissingIndex MissingIndex(Native.QueryPlanMissingIndexInfo index) =>
        new(index.Impact, index.CreateStatement);

    private static QueryPlanDiff Diff(Native.QueryPlanDiffInfo diff) => new(
        Verdict(diff.Verdict),
        [.. diff.Summary.Select(FieldChange)],
        [.. diff.NodeChanges.Select(NodeChange)],
        diff.HasChanges);

    private static PlanVerdict Verdict(Native.PlanVerdictTag verdict) => verdict switch
    {
        Native.PlanVerdictTag.Slower slower => new PlanVerdict.Slower(slower.Ratio),
        Native.PlanVerdictTag.Faster faster => new PlanVerdict.Faster(faster.Ratio),
        Native.PlanVerdictTag.ShapeChanged => PlanVerdict.ShapeChanged.Instance,
        Native.PlanVerdictTag.ValuesChanged => PlanVerdict.ValuesChanged.Instance,
        _ => PlanVerdict.Unchanged.Instance,
    };

    private static PlanNodeChange NodeChange(Native.PlanNodeChangeInfo change) => new(
        change.Kind switch
        {
            Native.PlanNodeChangeKindTag.Added => PlanNodeChangeKind.Added,
            Native.PlanNodeChangeKindTag.Removed => PlanNodeChangeKind.Removed,
            _ => PlanNodeChangeKind.Changed,
        },
        change.Path,
        change.Operation,
        change.Relation,
        change.Schema,
        change.Alias,
        [.. change.FieldChanges.Select(FieldChange)]);

    private static PlanFieldChange FieldChange(Native.PlanFieldChangeInfo change) => new(
        Field(change.Field),
        change.Unit is { } unit ? Unit(unit) : null,
        change.Before is { } before ? FieldValue(before) : null,
        change.After is { } after ? FieldValue(after) : null,
        change.Delta,
        change.Ratio,
        change.HasChange);

    private static PlanUnit Unit(Native.PlanUnitTag unit) => unit switch
    {
        Native.PlanUnitTag.Cost => PlanUnit.Cost,
        Native.PlanUnitTag.Count => PlanUnit.Count,
        Native.PlanUnitTag.Milliseconds => PlanUnit.Milliseconds,
        _ => PlanUnit.Bytes,
    };

    private static PlanField Field(Native.PlanFieldTag field) => field switch
    {
        Native.PlanFieldTag.Summary summary => new PlanField.Summary(summary.Value switch
        {
            Native.PlanSummaryMetricTag.TotalCost => PlanSummaryMetric.TotalCost,
            Native.PlanSummaryMetricTag.EstimatedRows => PlanSummaryMetric.EstimatedRows,
            Native.PlanSummaryMetricTag.PlanningTime => PlanSummaryMetric.PlanningTime,
            Native.PlanSummaryMetricTag.ExecutionTime => PlanSummaryMetric.ExecutionTime,
            _ => PlanSummaryMetric.NodeCount,
        }),
        Native.PlanFieldTag.Metric metric => new PlanField.Metric(metric.Value switch
        {
            Native.PlanNodeMetricTag.EstimatedStartupCost => PlanNodeMetric.EstimatedStartupCost,
            Native.PlanNodeMetricTag.EstimatedTotalCost => PlanNodeMetric.EstimatedTotalCost,
            Native.PlanNodeMetricTag.EstimatedRows => PlanNodeMetric.EstimatedRows,
            Native.PlanNodeMetricTag.EstimatedWidth => PlanNodeMetric.EstimatedWidth,
            Native.PlanNodeMetricTag.ActualStartupTime => PlanNodeMetric.ActualStartupTime,
            Native.PlanNodeMetricTag.ActualTotalTime => PlanNodeMetric.ActualTotalTime,
            Native.PlanNodeMetricTag.ActualRows => PlanNodeMetric.ActualRows,
            _ => PlanNodeMetric.ActualLoops,
        }),
        Native.PlanFieldTag.Property property => new PlanField.NamedProperty(property.Key),
        _ => throw new ArgumentOutOfRangeException(nameof(field)),
    };

    private static PlanFieldValue FieldValue(Native.PlanFieldValueTag value) => value switch
    {
        Native.PlanFieldValueTag.Number number => new PlanFieldValue.Number(number.Value),
        Native.PlanFieldValueTag.Text text => new PlanFieldValue.Text(text.Value),
        _ => throw new ArgumentOutOfRangeException(nameof(value)),
    };
}
