using TablePro.Interop;

namespace TablePro.App.Model;

// A column a rule can name: its name, and which of the columns of that name it is, from 0.
public readonly record struct RuleColumn(string Name, int Occurrence);

// What the rules editor and the cell menu do to a tab's highlight rules, as macOS and Linux do it.
public static class HighlightRuleEditing
{
    // The order the editor lists the conditions in, as Linux lists them.
    public static IReadOnlyList<FilterOperator> Operators { get; } =
    [
        FilterOperator.Equal,
        FilterOperator.NotEqual,
        FilterOperator.Greater,
        FilterOperator.GreaterOrEqual,
        FilterOperator.Less,
        FilterOperator.LessOrEqual,
        FilterOperator.Contains,
        FilterOperator.StartsWith,
        FilterOperator.EndsWith,
        FilterOperator.Like,
        FilterOperator.NotLike,
        FilterOperator.ILike,
        FilterOperator.IsNull,
        FilterOperator.IsNotNull,
        FilterOperator.In,
        FilterOperator.NotIn,
        FilterOperator.Between,
    ];

    public static IReadOnlyList<HighlightColor> Colors { get; } = Enum.GetValues<HighlightColor>();

    public static IReadOnlyList<RuleColumn> ColumnsOf(IReadOnlyList<string> names)
    {
        ArgumentNullException.ThrowIfNull(names);
        var seen = new Dictionary<string, int>(StringComparer.Ordinal);
        var columns = new List<RuleColumn>(names.Count);
        foreach (var name in names)
        {
            var occurrence = seen.GetValueOrDefault(name);
            seen[name] = occurrence + 1;
            columns.Add(new RuleColumn(name, occurrence));
        }
        return columns;
    }

    // Whether the rule names a column the result has; one that does not waits and colours nothing.
    public static bool Names(HighlightRule rule, IReadOnlyList<RuleColumn> columns)
    {
        ArgumentNullException.ThrowIfNull(rule);
        ArgumentNullException.ThrowIfNull(columns);
        return columns.Contains(new RuleColumn(rule.Column, rule.ColumnOccurrence));
    }

    // A new condition starts with the values it takes empty, and with Match case off, as Linux sets it.
    public static HighlightRule WithOperator(HighlightRule rule, FilterOperator op)
    {
        ArgumentNullException.ThrowIfNull(rule);
        if (rule.Operator == op)
        {
            return rule;
        }
        return rule with
        {
            Operator = op,
            Value = TableFilterDraft.ShapeOf(op) switch
            {
                FilterValueShape.None => null,
                FilterValueShape.Two => new FilterValue.Pair(string.Empty, string.Empty),
                FilterValueShape.List => new FilterValue.List([]),
                _ => new FilterValue.One(string.Empty),
            },
            CaseSensitive = false,
        };
    }

    // The editor's first box: the value, the bound from, or the list's items joined by commas.
    public static string FirstText(HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rule);
        return rule.Value switch
        {
            FilterValue.One one => one.Value,
            FilterValue.Pair pair => pair.Low,
            FilterValue.List list => string.Join(", ", list.Values),
            _ => string.Empty,
        };
    }

    public static string SecondText(HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rule);
        return rule.Value is FilterValue.Pair pair ? pair.High : string.Empty;
    }

    public static HighlightRule WithText(HighlightRule rule, string first, string second)
    {
        ArgumentNullException.ThrowIfNull(rule);
        ArgumentNullException.ThrowIfNull(first);
        ArgumentNullException.ThrowIfNull(second);
        return rule with
        {
            Value = TableFilterDraft.ShapeOf(rule.Operator) switch
            {
                FilterValueShape.None => null,
                FilterValueShape.Two => new FilterValue.Pair(first, second),
                FilterValueShape.List => new FilterValue.List(TableFilterDraft.SplitList(first)),
                _ => new FilterValue.One(first),
            },
        };
    }

    // Match case means nothing to the null tests, and ILIKE ignores case whatever the rule asks.
    public static bool TakesCase(FilterOperator op) =>
        op is not (FilterOperator.IsNull or FilterOperator.IsNotNull or FilterOperator.ILike);

    // The rule the cell menu offers for a cell, as macOS builds it: NULL is the null test and text is equal to the
    // value. A blob, a value read only in part and an empty text offer none.
    public static HighlightRule? QuickRule(
        HighlightRule start, RuleColumn column, CellValue value, HighlightTarget target, HighlightColor color)
    {
        ArgumentNullException.ThrowIfNull(start);
        ArgumentNullException.ThrowIfNull(value);
        var rule = start with
        {
            Column = column.Name,
            ColumnOccurrence = column.Occurrence,
            Target = target,
            Color = color,
            Enabled = true,
            CaseSensitive = false,
        };
        if (value.IsNull)
        {
            return rule with { Operator = FilterOperator.IsNull, Value = null };
        }
        if (value.IsDefault || value.Bytes is not null || value.TextCut || string.IsNullOrEmpty(value.Text))
        {
            return null;
        }
        return rule with { Operator = FilterOperator.Equal, Value = new FilterValue.One(value.Text) };
    }

    // Two rules that colour the same cells for the same reason, whatever colour or state each has.
    public static bool SameCondition(HighlightRule first, HighlightRule second)
    {
        ArgumentNullException.ThrowIfNull(first);
        ArgumentNullException.ThrowIfNull(second);
        return first with { Id = second.Id, Enabled = second.Enabled, Color = second.Color } is var aligned
            && aligned.SameAs(second);
    }

    // Only a new rule goes first: the order is the user's, and moving a recoloured rule up hands it another's rows.
    public static IReadOnlyList<HighlightRule> ApplyQuick(IReadOnlyList<HighlightRule> rules, HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rules);
        ArgumentNullException.ThrowIfNull(rule);
        var index = rules.ToList().FindIndex(kept => kept.Id == rule.Id || SameCondition(kept, rule));
        if (index < 0)
        {
            return [rule, .. rules];
        }
        var updated = rules.ToList();
        updated[index] = rule with { Id = rules[index].Id };
        return updated;
    }

    public static IReadOnlyList<HighlightRule> RemoveSameCondition(IReadOnlyList<HighlightRule> rules, HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rules);
        ArgumentNullException.ThrowIfNull(rule);
        return [.. rules.Where(kept => !SameCondition(kept, rule))];
    }

    public static IReadOnlyList<HighlightRule> Move(IReadOnlyList<HighlightRule> rules, int from, int to)
    {
        ArgumentNullException.ThrowIfNull(rules);
        if (from < 0 || from >= rules.Count || to < 0 || to >= rules.Count || from == to)
        {
            return rules;
        }
        var moved = rules.ToList();
        var rule = moved[from];
        moved.RemoveAt(from);
        moved.Insert(to, rule);
        return moved;
    }

    public static IReadOnlyList<HighlightRule> Replace(IReadOnlyList<HighlightRule> rules, HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rules);
        ArgumentNullException.ThrowIfNull(rule);
        return [.. rules.Select(kept => kept.Id == rule.Id ? rule : kept)];
    }
}
