using TablePro.Interop;

namespace TablePro.App.Model.QuickSwitcher;

// The palette's History rows: what the core's history lists as statements typed into an editor (core ADR 0095). A row
// of the palette's own connection opens there; another connection's names where it ran and opens there.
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
                Body = past.Sql,
                Payload = past.Sql,
                DatabaseName = past.Database,
                Target = own ? null : new PaletteTarget(connection, past.ConnectionName, past.Database, null),
            });
        }

        return items;
    }
}
