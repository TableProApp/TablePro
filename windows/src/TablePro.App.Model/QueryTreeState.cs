namespace TablePro.App.Model;

// What a tree's rows get back once a change settled: the row picked, the ones checked and the keyboard's place.
public sealed record QueryTreeState(string? Selected, IReadOnlySet<string> Checked, RowFocus? Focus)
{
    // A rebuild that starts before the last one put its state back finds a tree without it.
    public QueryTreeState Over(QueryTreeState? pending) => pending is null
        ? this
        : new QueryTreeState(
            Selected ?? pending.Selected,
            Checked.Union(pending.Checked).ToHashSet(StringComparer.Ordinal),
            Focus?.Over(pending.Focus) ?? pending.Focus);
}
