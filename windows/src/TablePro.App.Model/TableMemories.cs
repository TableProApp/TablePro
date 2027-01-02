using TablePro.Interop;

namespace TablePro.App.Model;

// What one file keeps for tables: the last filters, the filter presets, the column layouts or the highlight rules.
// Connections are named by TableFilterMemory.ConnectionKey.
public interface ITableMemory
{
    IReadOnlyList<string> Connections();

    // False when the file could not be written and still holds them.
    bool ForgetConnections(IReadOnlyCollection<string> connections);

    // For a connection that goes on under another key. What the new key already has stays.
    void CarryConnection(string before, string after, bool keep);
}

public sealed record TeamTablesFile
{
    // Empty once the account signed out: what a team's tables left then belongs to nobody. Null before any sign-in.
    public string? Owner { get; set; }

    // Deleted connections the next start clears again: a file may have refused, and an open tab may have written since.
    public IReadOnlyList<Guid> Deleted { get; set; } = [];
}

// What the tables of a connection leave on this computer, in every file at once: it goes when the connection does,
// whoever deleted it, and a team's goes with the sign-in it was made under.
public sealed class TableMemories
{
    private const string Saved = "id:";
    private const string Team = "team:";

    private readonly IReadOnlyList<ITableMemory> _memories;
    private readonly string _ownerPath;
    // Held over the files too: the launch clears them in the background while an account signs in or out.
    private readonly Lock _lock = new();
    private string? _owner;
    private IReadOnlyList<Guid> _deleted;
    // Of those, the ones an earlier run noted, and the ones this run has cleared. An open tab keeps what it writes until
    // the next start.
    private readonly HashSet<Guid> _earlier;
    private readonly HashSet<Guid> _cleared = [];

    // ownerPath names the file that says whose the teams' entries are, and what is still to be forgotten.
    public TableMemories(IReadOnlyList<ITableMemory> memories, string ownerPath)
    {
        ArgumentNullException.ThrowIfNull(memories);
        ArgumentException.ThrowIfNullOrEmpty(ownerPath);
        _memories = memories;
        _ownerPath = ownerPath;
        var noted = JsonFile.Read(ownerPath, ModelJson.Default.TeamTablesFile);
        _owner = noted?.Owner;
        _deleted = noted?.Deleted ?? [];
        _earlier = [.. _deleted];
    }

    public bool ForgetConnection(Guid id)
    {
        lock (_lock)
        {
            Note(_owner, [.. _deleted.Union([id])]);
            return Clear([id]);
        }
    }

    // Connections another device deleted, and those noted before, unless the library has them again. One that only left
    // the library is on neither list and keeps its entries. False while a file still holds one of them.
    public bool ForgetDeleted(LibraryDeletions library)
    {
        ArgumentNullException.ThrowIfNull(library);
        lock (_lock)
        {
            _cleared.ExceptWith(library.Held);
            _earlier.ExceptWith(library.Held);
            List<Guid> waiting = [.. _deleted.Where(id => !library.Held.Contains(id)).Union(library.DeletedElsewhere)];
            Note(_owner, waiting);
            if (!Clear([.. waiting.Where(id => !_cleared.Contains(id))]))
            {
                return false;
            }

            _earlier.ExceptWith(library.DeletedElsewhere);
            Note(_owner, [.. waiting.Where(id => !_earlier.Contains(id))]);
            return true;
        }
    }

    private bool Clear(IReadOnlyList<Guid> ids)
    {
        if (!Forget([.. ids.Select(id => TableFilterMemory.ConnectionKey(id, null))]))
        {
            return false;
        }

        _cleared.UnionWith(ids);
        return true;
    }

    // A library that is hidden, signed out or not read says nothing of what is gone.
    public void ForgetGoneTeamRows(TeamLibraryModel library)
    {
        ArgumentNullException.ThrowIfNull(library);
        if (library.LoadFailure is null && library.Owner is not null)
        {
            ForgetGoneTeamRows(library.Teams, library.Statuses, library.Scopes);
        }
    }

    // A connection its team deleted, and every one of a team this account left. A team says so only once it was read and
    // lists all it has, and the account left one only when the server's answer no longer names it: `scopes` is empty
    // until the server answered.
    public void ForgetGoneTeamRows(
        IReadOnlyList<TeamView> teams,
        IReadOnlyList<TeamScopeStatus> statuses,
        IReadOnlyList<string> scopes)
    {
        ArgumentNullException.ThrowIfNull(teams);
        ArgumentNullException.ThrowIfNull(statuses);
        ArgumentNullException.ThrowIfNull(scopes);
        Forget([.. Kept(Team).Where(Gone)]);

        bool Gone(string key)
        {
            var end = key.LastIndexOf('/');
            if (end < 0)
            {
                return false;
            }

            var id = key[Team.Length..end];
            if (!scopes.Contains(id))
            {
                return scopes.Count > 0;
            }

            return teams.FirstOrDefault(team => team.TeamId == id) is { } team
                && !TeamEncryptions.MayMissItems(team)
                && statuses.Any(status => status.TeamId == id && status.LastSynced is not null)
                && !team.Connections.Any(row => TableFilterMemory.ConnectionKey(row.Origin) == key);
        }
    }

    // Another account than the one the teams' entries are from starts without them. A computer that never noted one keeps
    // them, since they are from before it did.
    public void FollowTeamOwner(TeamLibraryOwner owner)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var name = owner.ApiOrigin + "|" + owner.AccountId;
        lock (_lock)
        {
            if (name == _owner)
            {
                return;
            }

            if (_owner is null || ForgetTeams())
            {
                Note(name, _deleted);
            }
            else
            {
                // The file still says nobody, so the next start tries again.
                _owner = name;
            }
        }
    }

    // At the sign-out. Noted first, so entries a file would not let go of are forgotten at the next sign-in or start.
    public bool ForgetTeams()
    {
        lock (_lock)
        {
            Note(string.Empty, _deleted);
            return Forget(Kept(Team));
        }
    }

    // What an earlier sign-out could not take out of a file.
    public void ForgetSignedOutTeams()
    {
        lock (_lock)
        {
            if (_owner is { Length: 0 })
            {
                Forget(Kept(Team));
            }
        }
    }

    // A file or a team's copy saved as a connection takes its tables' entries along. The team still has its copy, so
    // that one keeps its own.
    public void Become(SessionConnection opened, Guid saved)
    {
        ArgumentNullException.ThrowIfNull(opened);
        var before = TableFilterMemory.ConnectionKey(opened);
        foreach (var memory in _memories)
        {
            memory.CarryConnection(before, TableFilterMemory.ConnectionKey(saved, null), keep: opened.TeamRow is not null);
        }
    }

    private List<string> Kept(string kind) =>
    [
        .. _memories.SelectMany(memory => memory.Connections())
            .Where(key => key.StartsWith(kind, StringComparison.Ordinal))
            .Distinct(StringComparer.Ordinal),
    ];

    private bool Forget(List<string> connections)
    {
        if (connections.Count == 0)
        {
            return true;
        }

        var all = true;
        foreach (var memory in _memories)
        {
            all &= memory.ForgetConnections(connections);
        }

        return all;
    }

    private void Note(string? owner, IReadOnlyList<Guid> deleted)
    {
        if (owner == _owner && deleted.SequenceEqual(_deleted))
        {
            return;
        }

        _owner = owner;
        _deleted = deleted;
        try
        {
            JsonFile.Write(_ownerPath, new TeamTablesFile { Owner = owner, Deleted = deleted }, ModelJson.Default.TeamTablesFile);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
        }
    }
}
