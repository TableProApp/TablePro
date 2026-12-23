namespace TablePro.App.Model;

// Which tab a strip selects next. One strip holds every open connection's tabs.
public static class TabStrip
{
    // The tab a step away, around both ends; with none selected a step enters from the end it leaves. -1 for no tabs.
    public static int Step(int selected, int count, int step)
    {
        if (count <= 0)
        {
            return -1;
        }

        if (selected < 0 || selected >= count)
        {
            return step < 0 ? count - 1 : 0;
        }

        return (((selected + step) % count) + count) % count;
    }

    // The connection's own tab to show once some leave: the next one that stays, else the one before.
    public static T? Neighbour<T>(IReadOnlyList<T> own, T leaving, IReadOnlyCollection<T> removed)
        where T : class
    {
        ArgumentNullException.ThrowIfNull(own);
        ArgumentNullException.ThrowIfNull(removed);
        var at = own.TakeWhile(item => !ReferenceEquals(item, leaving)).Count();
        bool Stays(T item) => !removed.Any(gone => ReferenceEquals(gone, item));
        return own.Skip(at + 1).FirstOrDefault(Stays) ?? own.Take(at).LastOrDefault(Stays);
    }
}
