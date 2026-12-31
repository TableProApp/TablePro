namespace TablePro.App.Model;

// What a rebuild of a tree's rows puts back: the row picked, the ones checked, the keyboard focus and how far down the
// tree was, null when that stays as it is.
public sealed record QueryTreeState(string? Selected, IReadOnlySet<string> Checked, bool HasFocus, double? Offset = null)
{
    // A rebuild that starts before the last one put its state back finds a tree without it.
    public QueryTreeState Over(QueryTreeState? pending) => pending is null
        ? this
        : new QueryTreeState(
            Selected ?? pending.Selected,
            Checked.Union(pending.Checked).ToHashSet(StringComparer.Ordinal),
            HasFocus || pending.HasFocus,
            pending.Offset ?? Offset);
}
