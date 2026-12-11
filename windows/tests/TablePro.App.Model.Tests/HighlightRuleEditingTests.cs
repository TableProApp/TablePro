using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The rules editor and the cell menu change a tab's rules as macOS and Linux do; the rules come from the core.
public sealed class HighlightRuleEditingTests
{
    [Fact]
    public void ColumnsOfOneNameAreTold()
    {
        var columns = HighlightRuleEditing.ColumnsOf(["id", "status", "status"]);

        Assert.Equal([new RuleColumn("id", 0), new RuleColumn("status", 0), new RuleColumn("status", 1)], columns);
        Assert.True(HighlightRuleEditing.Names(HighlightRule.New("status") with { ColumnOccurrence = 1 }, columns));
        Assert.False(HighlightRuleEditing.Names(HighlightRule.New("status") with { ColumnOccurrence = 2 }, columns));
    }

    [Fact]
    public void ANewConditionStartsWithTheBoxesItTakesEmpty()
    {
        var rule = HighlightRule.New("amount") with { Value = new FilterValue.One("5"), CaseSensitive = true };

        var between = HighlightRuleEditing.WithOperator(rule, FilterOperator.Between);
        var list = HighlightRuleEditing.WithOperator(rule, FilterOperator.In);
        var none = HighlightRuleEditing.WithOperator(rule, FilterOperator.IsNull);

        Assert.Equal(new FilterValue.Pair("", ""), between.Value);
        Assert.False(between.CaseSensitive);
        Assert.IsType<FilterValue.List>(list.Value);
        Assert.Null(none.Value);
        Assert.Same(rule, HighlightRuleEditing.WithOperator(rule, FilterOperator.Equal));
        Assert.False(HighlightRuleEditing.TakesCase(FilterOperator.ILike));
        Assert.True(HighlightRuleEditing.TakesCase(FilterOperator.Contains));
    }

    [Fact]
    public void TypedTextFillsTheValueTheConditionTakes()
    {
        var list = HighlightRuleEditing.WithText(
            HighlightRuleEditing.WithOperator(HighlightRule.New("status"), FilterOperator.In), "a, b,,c ", "");
        var range = HighlightRuleEditing.WithText(
            HighlightRuleEditing.WithOperator(HighlightRule.New("amount"), FilterOperator.Between), "1", "9");

        Assert.Equal(["a", "b", "c"], Assert.IsType<FilterValue.List>(list.Value).Values);
        Assert.Equal("a, b, c", HighlightRuleEditing.FirstText(list));
        Assert.Equal(("1", "9"), (HighlightRuleEditing.FirstText(range), HighlightRuleEditing.SecondText(range)));
        Assert.True(range.IsValid);
    }

    [Fact]
    public void TheCellMenuOffersTheNullTestOrEqualityAndNothingForABlobOrACutValue()
    {
        var start = HighlightRule.New("status");
        var column = new RuleColumn("status", 1);

        var equal = HighlightRuleEditing.QuickRule(
            start, column, Text("error"), HighlightTarget.Cell, HighlightColor.Red);
        var none = HighlightRuleEditing.QuickRule(
            start, column, new CellValue("status", null, false, null, 0, false), HighlightTarget.Row, HighlightColor.Red);

        Assert.NotNull(equal);
        Assert.Equal((FilterOperator.Equal, "error", 1, HighlightTarget.Cell), (equal.Operator,
            HighlightRuleEditing.FirstText(equal), equal.ColumnOccurrence, equal.Target));
        Assert.Equal(FilterOperator.IsNull, none?.Operator);
        Assert.Null(HighlightRuleEditing.QuickRule(start, column, Text(""), HighlightTarget.Row, HighlightColor.Red));
        Assert.Null(HighlightRuleEditing.QuickRule(
            start, column, Text("long") with { TextCut = true }, HighlightTarget.Row, HighlightColor.Red));
        Assert.Null(HighlightRuleEditing.QuickRule(
            start, column, new CellValue("status", null, false, new byte[] { 1 }, 1, false), HighlightTarget.Row,
            HighlightColor.Red));
    }

    [Fact]
    public void AQuickRuleRecoloursItsSameConditionInPlaceAndANewOneGoesFirst()
    {
        var first = HighlightRule.New("a") with { Value = new FilterValue.One("1") };
        var second = HighlightRule.New("b") with { Value = new FilterValue.One("2") };
        IReadOnlyList<HighlightRule> rules = [first, second];

        var recoloured = HighlightRuleEditing.ApplyQuick(
            rules, HighlightRule.New("b") with { Value = new FilterValue.One("2"), Color = HighlightColor.Blue });
        var added = HighlightRuleEditing.ApplyQuick(
            rules, HighlightRule.New("c") with { Value = new FilterValue.One("3") });

        Assert.Equal([first.Id, second.Id], recoloured.Select(rule => rule.Id));
        Assert.Equal(HighlightColor.Blue, recoloured[1].Color);
        Assert.Equal(["c", "a", "b"], added.Select(rule => rule.Column));
        Assert.Equal(["a"], HighlightRuleEditing.RemoveSameCondition(rules, second with { Color = HighlightColor.Red })
            .Select(rule => rule.Column));
        Assert.Equal(["b", "a"], HighlightRuleEditing.Move(rules, 0, 1).Select(rule => rule.Column));
    }

    private static CellValue Text(string text) => new("status", text, false, null, 0, false);
}
