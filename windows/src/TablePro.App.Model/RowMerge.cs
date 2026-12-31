using System.Collections.ObjectModel;

namespace TablePro.App.Model;

public interface IMergedRow<TRow>
    where TRow : class, IMergedRow<TRow>
{
    // Names the row among its siblings across reads.
    string RowKey { get; }

    // The rows under it, null in a flat list.
    ObservableCollection<TRow>? Children { get; }

    // Shows what the newer row shows. Its children are merged after it.
    void Take(TRow newer);
}

// Turns the rows a list shows into the ones read last, one insert or removal at a time. A row that stays keeps its
// container, and with it the keyboard focus and the selection, which a cleared list drops.
public static class RowMerge
{
    // Pinned: the keys from the root to the focused row, which stay put while their neighbours move around them.
    public static void Into<TRow>(ObservableCollection<TRow> shown, IReadOnlyList<TRow> next, IReadOnlyList<string> pinned)
        where TRow : class, IMergedRow<TRow>
    {
        ArgumentNullException.ThrowIfNull(shown);
        ArgumentNullException.ThrowIfNull(next);
        ArgumentNullException.ThrowIfNull(pinned);
        var places = new Dictionary<string, int>(StringComparer.Ordinal);
        for (var index = 0; index < next.Count; index++)
        {
            places.TryAdd(next[index].RowKey, index);
        }

        for (var index = shown.Count - 1; index >= 0; index--)
        {
            if (!places.ContainsKey(shown[index].RowKey))
            {
                shown.RemoveAt(index);
            }
        }

        var pin = pinned.Count == 0 ? -1 : shown.TakeWhile(row => row.RowKey != pinned[0]).Count();
        var stays = LongestRun([.. shown.Select(row => places[row.RowKey])], pin < shown.Count ? pin : -1);
        var moving = new Dictionary<string, TRow>(StringComparer.Ordinal);
        for (var index = shown.Count - 1; index >= 0; index--)
        {
            if (!stays.Contains(index))
            {
                moving[shown[index].RowKey] = shown[index];
                shown.RemoveAt(index);
            }
        }

        for (var index = 0; index < next.Count; index++)
        {
            var newer = next[index];
            if (index < shown.Count && shown[index].RowKey == newer.RowKey)
            {
                Update(shown[index], newer, pinned);
            }
            else if (moving.Remove(newer.RowKey, out var moved))
            {
                Update(moved, newer, pinned);
                shown.Insert(index, moved);
            }
            else
            {
                shown.Insert(index, newer);
            }
        }
    }

    // The rows from the root to the one with the key; empty when none has it.
    public static IReadOnlyList<TRow> PathTo<TRow>(IEnumerable<TRow> rows, Func<TRow, bool> matches)
        where TRow : class, IMergedRow<TRow>
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(matches);
        foreach (var row in rows)
        {
            if (matches(row))
            {
                return [row];
            }

            if (row.Children is { } children && PathTo(children, matches) is { Count: > 0 } below)
            {
                return [row, .. below];
            }
        }

        return [];
    }

    // The path the focus takes when the merge comes: the same one while its row stays, else to the next row beside it
    // that stays, else the one before, else the row above them. Empty when none of them stays.
    public static IReadOnlyList<TRow> Neighbor<TRow>(
        IReadOnlyList<TRow> shown, IReadOnlyList<TRow> next, IReadOnlyList<TRow> path)
        where TRow : class, IMergedRow<TRow>
    {
        ArgumentNullException.ThrowIfNull(shown);
        ArgumentNullException.ThrowIfNull(next);
        ArgumentNullException.ThrowIfNull(path);
        List<TRow> kept = [];
        foreach (var row in path)
        {
            if (next.FirstOrDefault(newer => newer.RowKey == row.RowKey) is not { } same)
            {
                var staying = next.Select(newer => newer.RowKey).ToHashSet(StringComparer.Ordinal);
                var place = shown.TakeWhile(each => !ReferenceEquals(each, row)).Count();
                if (shown.Skip(place + 1).Concat(shown.Take(place).Reverse())
                    .FirstOrDefault(each => staying.Contains(each.RowKey)) is { } beside)
                {
                    kept.Add(beside);
                }

                return kept;
            }

            kept.Add(row);
            shown = row.Children ?? [];
            next = same.Children ?? [];
        }

        return kept;
    }

    private static void Update<TRow>(TRow row, TRow newer, IReadOnlyList<string> pinned)
        where TRow : class, IMergedRow<TRow>
    {
        row.Take(newer);
        if (row.Children is { } children)
        {
            Into(children, newer.Children ?? [], pinned.Count > 0 && pinned[0] == row.RowKey ? [.. pinned.Skip(1)] : []);
        }
    }

    // The indexes of the longest run of places that already ascend, through the pinned one when there is one: the
    // fewest rows then move.
    private static HashSet<int> LongestRun(int[] places, int pin)
    {
        var before = new int[places.Length];
        List<int> ends = [];
        for (var index = 0; index < places.Length; index++)
        {
            if (pin >= 0 && index != pin && index < pin != places[index] < places[pin])
            {
                continue;
            }

            var low = 0;
            var high = ends.Count;
            while (low < high)
            {
                var middle = (low + high) / 2;
                if (places[ends[middle]] < places[index])
                {
                    low = middle + 1;
                }
                else
                {
                    high = middle;
                }
            }

            before[index] = low == 0 ? -1 : ends[low - 1];
            if (low == ends.Count)
            {
                ends.Add(index);
            }
            else
            {
                ends[low] = index;
            }
        }

        HashSet<int> run = [];
        for (var index = ends.Count == 0 ? -1 : ends[^1]; index >= 0; index = before[index])
        {
            run.Add(index);
        }

        return run;
    }
}
