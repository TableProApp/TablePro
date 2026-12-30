namespace TablePro.App.Model;

// What a rebuild of the saved queries' rows puts back: the row picked, the ones checked, and the keyboard focus.
public sealed record QueryTreeState(string? Selected, IReadOnlySet<string> Checked, bool HasFocus)
{
    // A rebuild that starts before the last one put its state back finds a tree without it.
    public QueryTreeState Over(QueryTreeState? pending) => pending is null
        ? this
        : new QueryTreeState(
            Selected ?? pending.Selected,
            Checked.Union(pending.Checked).ToHashSet(StringComparer.Ordinal),
            HasFocus || pending.HasFocus);
}
