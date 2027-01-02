using System.Globalization;

namespace TablePro.App.Model;

public sealed record ResultTabEntry(
    Guid Id,
    string Label,
    string? Sql,
    bool IsPinned,
    bool IsComparable,
    bool Truncated = false,
    bool FromCurrentRun = true);

// Tracks result tabs across runs: pinned results stay first and survive new, empty, or failed runs.
public sealed class ResultTabStrip
{
    public const int MaximumInlineTabs = 6;

    private readonly List<ResultTabEntry> _entries = [];

    public IReadOnlyList<ResultTabEntry> Entries => _entries;

    public Guid? ActiveId { get; private set; }

    public ResultTabEntry? Active => ActiveId is { } id ? Find(id) : null;

    public bool OffersInlineTabs => _entries.Count is >= 2 and <= MaximumInlineTabs;

    public int PinnedCount => _entries.Count(entry => entry.IsPinned);

    // Replaces unpinned entries with the new run's results while preserving every pinned entry at the front.
    public IReadOnlyList<ResultTabEntry> ReplaceUnpinned(IReadOnlyList<ResultTabEntry> incoming)
    {
        ArgumentNullException.ThrowIfNull(incoming);
        var removed = _entries.Where(entry => !entry.IsPinned).ToList();
        var pinned = _entries
            .Where(entry => entry.IsPinned)
            .Select(entry => entry with { FromCurrentRun = false })
            .ToList();
        _entries.Clear();
        _entries.AddRange(pinned);
        _entries.AddRange(incoming.Select(entry => entry with { IsPinned = false, FromCurrentRun = true }));

        if (incoming.Count > 0)
        {
            ActiveId = incoming[0].Id;
        }
        else if (ActiveId is { } current && Find(current) is not null)
        {
            // Keep the active pinned result selected when a new run produces no rows or fails.
        }
        else
        {
            ActiveId = _entries.Count > 0 ? _entries[0].Id : null;
        }

        return removed;
    }

    public bool Select(Guid id)
    {
        if (Find(id) is null)
        {
            return false;
        }

        ActiveId = id;
        return true;
    }

    public bool TogglePin(Guid id)
    {
        var index = IndexOf(id);
        if (index < 0)
        {
            return false;
        }

        var updated = _entries[index] with { IsPinned = !_entries[index].IsPinned };
        _entries.RemoveAt(index);
        if (updated.IsPinned)
        {
            var insertAt = _entries.FindLastIndex(entry => entry.IsPinned) + 1;
            _entries.Insert(insertAt, updated);
        }
        else
        {
            var firstUnpinned = _entries.FindIndex(entry => !entry.IsPinned);
            _entries.Insert(firstUnpinned < 0 ? _entries.Count : firstUnpinned, updated);
        }

        return true;
    }

    public bool CanClose(Guid id) => Find(id) is { IsPinned: false };

    public ResultTabEntry? Close(Guid id)
    {
        var index = IndexOf(id);
        if (index < 0 || _entries[index].IsPinned)
        {
            return null;
        }

        var removed = _entries[index];
        _entries.RemoveAt(index);
        if (ActiveId == id)
        {
            ActiveId = _entries.Count == 0
                ? null
                : _entries[Math.Min(index, _entries.Count - 1)].Id;
        }

        return removed;
    }

    // Closes every unpinned entry except `keepId`; pinned entries always remain.
    public IReadOnlyList<ResultTabEntry> CloseOthers(Guid keepId)
    {
        if (Find(keepId) is null)
        {
            return [];
        }

        var removed = _entries.Where(entry => !entry.IsPinned && entry.Id != keepId).ToList();
        _entries.RemoveAll(entry => !entry.IsPinned && entry.Id != keepId);
        ActiveId = keepId;
        return removed;
    }

    public void UpdateLabel(Guid id, string label)
    {
        ArgumentNullException.ThrowIfNull(label);
        var index = IndexOf(id);
        if (index >= 0)
        {
            _entries[index] = _entries[index] with { Label = label };
        }
    }

    // Appends "(2)", "(3)", ... when multiple entries share the same label so tabs stay distinguishable.
    public IReadOnlyList<string> DisplayLabels()
    {
        var totals = new Dictionary<string, int>(StringComparer.Ordinal);
        foreach (var entry in _entries)
        {
            totals[entry.Label] = totals.GetValueOrDefault(entry.Label) + 1;
        }

        var seen = new Dictionary<string, int>(StringComparer.Ordinal);
        var labels = new List<string>(_entries.Count);
        foreach (var entry in _entries)
        {
            if (totals[entry.Label] == 1)
            {
                labels.Add(entry.Label);
                continue;
            }

            var occurrence = seen.GetValueOrDefault(entry.Label) + 1;
            seen[entry.Label] = occurrence;
            labels.Add(occurrence == 1
                ? entry.Label
                : string.Format(CultureInfo.CurrentCulture, "{0} ({1})", entry.Label, occurrence));
        }

        return labels;
    }

    public ResultTabEntry? Find(Guid id) => _entries.FirstOrDefault(entry => entry.Id == id);

    private int IndexOf(Guid id) => _entries.FindIndex(entry => entry.Id == id);
}
