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
        var before = _items.ToDictionary(Key);
        var shown = Shown;
        _items = items;
        Shown = [.. items.Take(PageSize)];
        foreach (var item in items)
        {
            if (before.TryGetValue(Key(item), out var old) && old.Digest != item.Digest)
            {
                _overtaken.Add(Key(item));
            }
        }

        var now = Shown.ToDictionary(Key);
        foreach (var (key, choice) in _choices.ToList())
        {
            // This computer's own copy can change too, and a Keep given before the warning showed doesn't answer it.
            var warnsNow = now.TryGetValue(key, out var item) && item.DestinationChanged
                && !(before.TryGetValue(key, out var old) && old.DestinationChanged);
            if (item is null || item.Digest != choice.Digest || (choice.Keep && (warnsNow || !CanKeep(item))))
            {
                _choices.Remove(key);
            }
        }

        return !shown.Select(Seen).SequenceEqual(Shown.Select(Seen));
    }

    public static bool CanKeep(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return item.Reason is not (TeamUndecidedReason.Refused or TeamUndecidedReason.SameId);
    }

    // Resume sends a refused item again. One that holds a secret stays refused, since an edit keeps a member no app knows.
    public static bool CanTryAgain(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return item.Reason == TeamUndecidedReason.Refused && item.Code != "secret_key";
    }

    // The refusals with words of their own; the general ones cover any other.
    public static string ReasonKey(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return item is { Reason: TeamUndecidedReason.Refused, Code: "quota_exceeded" or "too_large" or "secret_key" }
            ? "TeamDecisionRefused_" + item.Code
            : "TeamDecisionReason_" + item.Reason;
    }

    public bool? ChoiceOf(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return _choices.TryGetValue(Key(item), out var choice) ? choice.Keep : null;
    }

    public void Choose(TeamUndecidedItem item, bool keep)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (!keep || CanKeep(item))
        {
            _choices[Key(item)] = (item.Digest, keep);
        }
    }

    // The item changed while the list was open, so the copy on screen isn't the one first shown.
    public bool Overtaken(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return _overtaken.Contains(Key(item));
    }

    private static ((string Kind, string Id) Key, string Digest, TeamUndecidedReason Reason, bool Moved) Seen(
        TeamUndecidedItem item) => (Key(item), item.Digest, item.Reason, item.DestinationChanged);

    // Ids that differ only in case are two items here.
    private static (string Kind, string Id) Key(TeamUndecidedItem item) => (item.KindName, item.Id);
}

// One thing a connection's copy sets, by its field's label. PartHidden says the value isn't shown whole.
public sealed record TeamShownFact(string Field, string Value, bool PartHidden);

// What the owner reads before they vouch for a copy to the whole team: all of it, but for what can hold a password.
public static class TeamShownFacts
{
    public static IReadOnlyList<TeamShownFact> Of(TeamConnectionShown shown)
    {
        ArgumentNullException.ThrowIfNull(shown);
        TeamShownFact?[] facts =
        [
            Plain("type", shown.Engine),
            Destination("host", shown.Host),
            Plain("port", shown.Port),
            Destination("database", shown.Database),
            Plain("username", shown.Username),
            Destination("sshHost", shown.SshHost),
            Plain("tunnelCommand", shown.TunnelCommand),
            Plain("startupCommands", shown.StartupCommands),
        ];
        return [.. facts.OfType<TeamShownFact>()];
    }

    // Null for a member named like a secret, whose value the core never gives.
    public static TeamShownFact? Of(TeamMemberShown member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return member.Value switch
        {
            null => null,
            var value when value.Contains("://", StringComparison.Ordinal) => Destination(member.Path, value),
            var value => new TeamShownFact(member.Path, value, false),
        };
    }

    private static TeamShownFact? Plain(string field, string? value) =>
        string.IsNullOrEmpty(value) ? null : new TeamShownFact(field, value, false);

    private static TeamShownFact? Destination(string field, string? value)
    {
        if (string.IsNullOrEmpty(value))
        {
            return null;
        }

        var shown = DestinationText.Shown(value);
        return new TeamShownFact(field, shown, shown != value.Trim());
    }
}
