using TablePro.Interop;

namespace TablePro.App.Model;

// The owner's Keep or Remove answers while a library is encrypted (core ADR 0152, Turning it on). Nothing is chosen for
// them, since a dishonest server could add items for the owner to vouch for, and an answer holds only for the copy shown.
public sealed class TeamItemDecisions
{
    // More at once would be answered without being read.
    public const int PageSize = 50;

    private readonly Dictionary<(string Kind, string Id), (string Digest, bool Keep)> _choices = [];
    private readonly HashSet<(string Kind, string Id)> _overtaken = [];
    private IReadOnlyList<TeamUndecidedItem> _items = [];

    public IReadOnlyList<TeamUndecidedItem> Shown { get; private set; } = [];

    public int Later => _items.Count - Shown.Count;

    public int Keeps => _choices.Values.Count(choice => choice.Keep);

    public int Removes => _choices.Values.Count(choice => !choice.Keep);

    public bool CanApply => _choices.Count > 0;

    public IReadOnlyList<TeamItemDecision> Decisions =>
    [
        .. Shown.Where(item => _choices.ContainsKey(Key(item)))
            .Select(item => new TeamItemDecision(item.KindName, item.Id, item.Digest, _choices[Key(item)].Keep)),
    ];

    // True when the items on screen changed. An answer whose item changed since is dropped.
    public bool Follow(IReadOnlyList<TeamUndecidedItem> items)
    {
        ArgumentNullException.ThrowIfNull(items);
        var before = _items.ToDictionary(Key, item => item.Digest);
        var shown = Shown;
        _items = items;
        Shown = [.. items.Take(PageSize)];
        foreach (var item in items)
        {
            if (before.TryGetValue(Key(item), out var digest) && digest != item.Digest)
            {
                _overtaken.Add(Key(item));
            }
        }

        var now = Shown.ToDictionary(Key, item => item.Digest);
        foreach (var (key, choice) in _choices.ToList())
        {
            if (!now.TryGetValue(key, out var digest) || digest != choice.Digest)
            {
                _choices.Remove(key);
            }
        }

        return !shown.Select(item => (Key(item), item.Digest)).SequenceEqual(Shown.Select(item => (Key(item), item.Digest)));
    }

    public bool? ChoiceOf(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return _choices.TryGetValue(Key(item), out var choice) ? choice.Keep : null;
    }

    public void Choose(TeamUndecidedItem item, bool keep)
    {
        ArgumentNullException.ThrowIfNull(item);
        _choices[Key(item)] = (item.Digest, keep);
    }

    // The item changed while the list was open, so the copy on screen isn't the one first shown.
    public bool Overtaken(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return _overtaken.Contains(Key(item));
    }

    // Ids that differ only in case are two items here.
    private static (string Kind, string Id) Key(TeamUndecidedItem item) => (item.KindName, item.Id);
}
