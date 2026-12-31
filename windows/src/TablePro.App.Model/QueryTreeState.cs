namespace TablePro.App.Model;

// What a tree's rows get back once a change settled: the row picked, the ones checked, and the row that had the
// keyboard focus when it moved elsewhere in the tree.
public sealed record QueryTreeState(string? Selected, IReadOnlySet<string> Checked, string? Focused)
{
    // A rebuild that starts before the last one put its state back finds a tree without it.
    public QueryTreeState Over(QueryTreeState? pending) => pending is null
        ? this
        : new QueryTreeState(
            Selected ?? pending.Selected,
            Checked.Union(pending.Checked).ToHashSet(StringComparer.Ordinal),
            Focused ?? pending.Focused);
}
