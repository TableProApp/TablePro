using TablePro.Interop;

namespace TablePro.App.Model;

// Unsent edits to a vault or a team this account no longer reaches. Name is null after a restart: the core keeps no name
// of what the account lost.
public sealed record KeptTeamEdits(string Scope, string? Name, IReadOnlyList<UnsentTeamEdit> Edits)
{
    // My Queries has no place for a connection.
    public IReadOnlyList<TeamItemRef> Copyable =>
        [.. Edits.Where(edit => !edit.Deletion && edit.Item.Kind != TeamItemKind.Connection).Select(edit => edit.Item)];
}

public sealed partial class TeamLibraryModel
{
    private readonly Dictionary<string, string> _names = new(StringComparer.Ordinal);
    private readonly HashSet<string> _copiedKept = new(StringComparer.Ordinal);

    // Teams the account left once the plan ended, which the core still names for their unsent edits.
    private readonly HashSet<string> _left = new(StringComparer.Ordinal);

    // The core keeps them until the person discards them (core ADR 0051).
    public IReadOnlyList<KeptTeamEdits> Kept
    {
        get
        {
            var lost = Unsent
                .Where(edit => edit is { State: UnsentTeamEditState.Refused, Code: UnknownTeam }
                    || _left.Contains(edit.TeamId))
                .Select(edit => edit.TeamId)
                .ToHashSet(StringComparer.Ordinal);
            return [.. Unsent.Where(edit => lost.Contains(edit.TeamId))
                .GroupBy(edit => edit.TeamId, StringComparer.Ordinal)
                .OrderBy(group => group.Key, StringComparer.Ordinal)
                .Select(group => new KeptTeamEdits(group.Key, _names.GetValueOrDefault(group.Key), [.. group]))];
        }
    }

    public bool IsCopied(KeptTeamEdits kept)
    {
        ArgumentNullException.ThrowIfNull(kept);
        return _copiedKept.Contains(kept.Scope);
    }

    // Null once the copies are in My Queries; else why not.
    public async Task<CoreError?> CopyKeptAsync(KeptTeamEdits kept)
    {
        ArgumentNullException.ThrowIfNull(kept);
        var epoch = _epoch;
        try
        {
            await CopyToMyQueriesAsync(Destination(kept.Scope), kept.Copyable).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return error;
        }

        if (epoch == _epoch)
        {
            _copiedKept.Add(kept.Scope);
            Changed?.Invoke(this, EventArgs.Empty);
        }

        return null;
    }

    public async Task<CoreError?> DiscardKeptAsync(KeptTeamEdits kept, TeamLibraryOwner owner)
    {
        ArgumentNullException.ThrowIfNull(kept);
        var failure = await DiscardAsync(kept.Scope, owner).ConfigureAwait(true);
        if (failure is null)
        {
            _copiedKept.Remove(kept.Scope);
        }

        return failure;
    }

    private void ShowTeams(IReadOnlyList<TeamView> views)
    {
        foreach (var team in views)
        {
            if (!string.IsNullOrWhiteSpace(team.Name))
            {
                _names[team.TeamId] = team.Name;
            }
        }

        _left.Clear();
        if (_planEnded())
        {
            _left.UnionWith(views.Where(team => team.Role is null).Select(team => team.TeamId));
        }

        Teams = _left.Count == 0 ? views : [.. views.Where(team => !_left.Contains(team.TeamId))];
    }

    private void ForgetKept()
    {
        _names.Clear();
        _copiedKept.Clear();
        _left.Clear();
    }
}
