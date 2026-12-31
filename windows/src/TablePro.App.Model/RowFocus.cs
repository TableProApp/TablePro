namespace TablePro.App.Model;

// Where the keyboard belongs while a list's rows change. Row had it when the merge began; Beside has it meanwhile, which
// is Row itself unless that left its place.
public sealed record RowFocus(string Row, string? Beside)
{
    // The row to give the keyboard to, null once it is there or the person moved on. WinUI puts the focus on the selected
    // row whenever that row's place in the list changes, so finding it there says nothing about the person.
    public string? Target(string on, string? selected, Func<string, bool> isShown)
    {
        ArgumentNullException.ThrowIfNull(isShown);
        var wanted = isShown(Row) ? Row : Beside;
        return wanted is not null && on != wanted && (on == Beside || on == selected) ? wanted : null;
    }

    // A merge that starts before the last one settled finds the keyboard where that one left it.
    public RowFocus Over(RowFocus? pending) =>
        pending is not null && (Row == pending.Beside || Row == pending.Row) ? this with { Row = pending.Row } : this;
}
