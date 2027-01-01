using System.Globalization;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryPlanComparisonTests
{
    [Fact]
    public void RawTextLineDiffMarksUnchangedRemovedAndAddedLines()
    {
        var lines = QueryPlanComparison.DiffLines(
            ["a", "b", "c"],
            ["a", "x", "c", "d"]);

        Assert.Equal(
            [
                new PlanDiffLine(PlanDiffLineKind.Unchanged, "a"),
                new PlanDiffLine(PlanDiffLineKind.Removed, "b"),
                new PlanDiffLine(PlanDiffLineKind.Added, "x"),
                new PlanDiffLine(PlanDiffLineKind.Unchanged, "c"),
                new PlanDiffLine(PlanDiffLineKind.Added, "d"),
            ],
            lines);
    }

    [Fact]
    public void BoundedLinesCapsAtTwoThousandLines()
    {
        var text = string.Join('\n', Enumerable.Range(0, QueryPlanComparison.MaximumComparedLines + 50));

        var (lines, truncated) = QueryPlanComparison.BoundedLines(text);

        Assert.True(truncated);
        Assert.Equal(QueryPlanComparison.MaximumComparedLines, lines.Count);
    }

    [Fact]
    public void CompareUsesStructuredDiffForParsedPlansAndFallsBackToRawText()
    {
        var parsed = QueryPlanComparison.Compare(
            "sqliteQueryPlan",
            "2\t0\t0\tSCAN people",
            "2\t0\t0\tSEARCH people USING INDEX idx_name (name=?)");
        var diff = Assert.IsType<PlanComparisonContent.Diff>(parsed);
        Assert.IsType<PlanVerdict.ShapeChanged>(diff.Value.Verdict);

        var raw = QueryPlanComparison.Compare("plainText", "old\nline", "new\nline");
        var text = Assert.IsType<PlanComparisonContent.RawText>(raw);
        Assert.False(text.Truncated);
        Assert.Contains(text.Lines, l => l.Kind == PlanDiffLineKind.Removed && l.Text == "old");
        Assert.Contains(text.Lines, l => l.Kind == PlanDiffLineKind.Added && l.Text == "new");
    }

    [Fact]
    public void ValueAndDeltaFormattingUsesInvariantOrSpecifiedCulture()
    {
        var culture = CultureInfo.InvariantCulture;
        Assert.Equal("-", QueryPlanComparison.FormatValue(null, PlanUnit.Cost, culture));
        Assert.Equal("52,000,000", QueryPlanComparison.FormatValue(new PlanFieldValue.Number(52_000_000), PlanUnit.Cost, culture));
        Assert.Equal("12.5 ms", QueryPlanComparison.FormatValue(new PlanFieldValue.Number(12.5), PlanUnit.Milliseconds, culture));
        Assert.Equal("256 B", QueryPlanComparison.FormatValue(new PlanFieldValue.Number(256), PlanUnit.Bytes, culture));

        var change = new PlanFieldChange(
            new PlanField.Summary(PlanSummaryMetric.ExecutionTime),
            PlanUnit.Milliseconds,
            new PlanFieldValue.Number(100),
            new PlanFieldValue.Number(200),
            100,
            2.0,
            HasChange: true);
        Assert.Equal("+100 ms (2.0x)", QueryPlanComparison.FormatDelta(change, culture));
        Assert.Equal("4.0x", QueryPlanComparison.FormatRatio(4.0, culture));
    }
}
