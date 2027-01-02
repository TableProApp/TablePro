using System.Globalization;
using System.Text;
using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

// A page's rows by primary key, which finds a row again wherever the next read put it.
public static class RowKeys
{
    // A key two rows share, which finds neither.
    internal const int Shared = -1;

    internal static List<int> Columns(IReadOnlyList<EditColumn> columns) =>
        [.. Enumerable.Range(0, columns.Count).Where(column => columns[column].PrimaryKey)];

    // Each key column read once; null without a key, or with one that cannot be read.
    public static IReadOnlyList<string>? Read(IReadOnlyList<EditColumn> columns, int rowCount, StoredValueReader stored)
    {
        ArgumentNullException.ThrowIfNull(columns);
        ArgumentNullException.ThrowIfNull(stored);
        var key = Columns(columns);
        if (key.Count == 0)
        {
            return null;
        }

        if (rowCount == 0)
        {
            return [];
        }

        IReadOnlyList<StoredValue>[] values;
        try
        {
            values = [.. key.Select(column => stored(column, 0, rowCount))];
        }
        catch (TableProException)
        {
            return null;
        }

        // A row a key column did not read cannot be found.
        var keys = new string[Math.Min(rowCount, values.Min(column => column.Count))];
        var parts = new StoredValue[key.Count];
        for (var row = 0; row < keys.Length; row++)
        {
            for (var part = 0; part < parts.Length; part++)
            {
                parts[part] = values[part][row];
            }

            keys[row] = Joined(parts);
        }

        return keys;
    }

    // One row's key as Read gives it.
    internal static string? At(IReadOnlyList<EditColumn> columns, int row, StoredValueReader stored)
    {
        var key = Columns(columns);
        if (key.Count == 0)
        {
            return null;
        }

        try
        {
            var parts = key.Select(column => stored(column, row, 1)).ToList();
            return parts.Any(part => part.Count == 0) ? null : Joined([.. parts.Select(part => part[0])]);
        }
        catch (TableProException)
        {
            return null;
        }
    }

    internal static Dictionary<string, int> Index(IReadOnlyList<string> keys)
    {
        var rows = new Dictionary<string, int>(keys.Count, StringComparer.Ordinal);
        for (var row = 0; row < keys.Count; row++)
        {
            if (!rows.TryAdd(keys[row], row))
            {
                rows[keys[row]] = Shared;
            }
        }

        return rows;
    }

    // Kind and length first, so a BLOB and a text that read alike differ; a NULL holds its column's kind, so not that.
    internal static string Joined(StoredValue[] parts)
    {
        var joined = new StringBuilder();
        foreach (var part in parts)
        {
            if (part.Text is null)
            {
                joined.Append("-;");
            }
            else
            {
                joined.Append(((byte)part.Kind).ToString(CultureInfo.InvariantCulture)).Append(':')
                    .Append(part.Text.Length.ToString(CultureInfo.InvariantCulture)).Append(':').Append(part.Text);
            }
        }

        return joined.ToString();
    }

    // The place in the rows read after, each row where its key went. A row that is gone leaves the view where it was
    // by position, and leaves the selection.
    public static GridPlace Follow(GridPlace place, IReadOnlyList<string> before, IReadOnlyList<string> after)
    {
        ArgumentNullException.ThrowIfNull(place);
        ArgumentNullException.ThrowIfNull(before);
        ArgumentNullException.ThrowIfNull(after);
        var rows = Index(after);
        int? Now(int row) =>
            row >= 0 && row < before.Count && rows.TryGetValue(before[row], out var at) && at != Shared ? at : null;

        var followed = place with { FirstRow = place.FirstRow is { } first ? Now(first) ?? first : null };
        var focus = Now(place.FocusRow);
        if (place.Kind == SelectionKind.All)
        {
            return followed with { FocusRow = focus ?? place.FocusRow };
        }

        var anchor = place.AnchorRow ?? place.FocusRow;
        var from = Math.Min(anchor, place.FocusRow);
        var kept = new List<int>();
        for (var row = from; row <= Math.Max(anchor, place.FocusRow); row++)
        {
            if (Now(row) is { } now)
            {
                kept.Add(now);
            }
        }

        if (kept.Count == 0)
        {
            return followed.FocusOnly(place.FocusRow);
        }

        var (low, high) = (kept.Min(), kept.Max());
        if (high - low + 1 != kept.Count)
        {
            // The grid selects one range, and one over scattered rows would take in the rows between them.
            return followed.FocusOnly(focus ?? kept[0]);
        }

        var focusIsLow = focus == low || (focus != high && place.FocusRow <= anchor);
        return followed with { AnchorRow = focusIsLow ? high : low, FocusRow = focusIsLow ? low : high };
    }
}
