using TablePro.Interop;

namespace TablePro.App.Model.QuickSwitcher;

// Another connection's row names where it ran, since it opens there (docs/decisions/0042).
public static class PalettePastQueries
{
    public static IReadOnlyList<PaletteItem> Items(
        IReadOnlyList<PastQuery> found,
        Guid? ownConnection,
        Func<string, string?, string> place)
    {
        ArgumentNullException.ThrowIfNull(found);
        ArgumentNullException.ThrowIfNull(place);
        var items = new List<PaletteItem>(found.Count);
        foreach (var past in found)
        {
            if (past.ConnectionId is not { } connection)
            {
                continue;
            }

            var own = connection == ownConnection;
            items.Add(new PaletteItem
            {
                FrecencyKey = past.Key,
                Name = past.Name,
                Kind = PaletteItemKind.History,
                Subtitle = own ? past.Database ?? string.Empty : place(past.ConnectionName, past.Database),
                Body = past.Head,
                HistoryId = past.Id,
                DatabaseName = past.Database,
                Target = own ? null : new PaletteTarget(connection, past.ConnectionName, past.Database, null),
            });
        }

        return items;
    }
}
