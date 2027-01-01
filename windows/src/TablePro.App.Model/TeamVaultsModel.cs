using TablePro.Interop;

namespace TablePro.App.Model;

// A team as the vault views name it: its own id and name, whatever its first vault is called.
public sealed record VaultTeam(string Id, string? Name);

// What the server says of each team's vaults: all of them to the team's owner and admins, their own to anyone else. A
// team the server keeps vaults closed to has no list, and shows nothing of vaults. Everything runs on the UI thread.
public sealed class TeamVaultsModel
{
    // A sync pass ends every few minutes, and between two visits only a menu waits for this list.
    private static readonly TimeSpan ReadInterval = TimeSpan.FromMinutes(10);

    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly Func<Task<IReadOnlyList<VaultTeam>>>? _memberships;
    private readonly TimeProvider _time;
    private readonly Dictionary<string, TeamVaultList> _lists = new(StringComparer.Ordinal);
    private readonly Dictionary<string, CoreError> _failures = new(StringComparer.Ordinal);
    // The newest read of each team; an older one still out changes nothing here.
    private readonly Dictionary<string, int> _reads = new(StringComparer.Ordinal);
    private readonly Dictionary<string, DateTimeOffset> _readAt = new(StringComparer.Ordinal);
    private readonly HashSet<string> _paused = new(StringComparer.Ordinal);
    private readonly HashSet<string> _withVaults = new(StringComparer.Ordinal);
    private IReadOnlyList<TeamView> _views = [];
    private IReadOnlyList<VaultTeam> _memberOf = [];
    private DateTimeOffset? _memberOfAt;
    private bool _following;
    private string _scopes = string.Empty;
    private int _signIn;

    // Memberships are the account's teams, which name one whose vaults this person is in none of: Team Library doesn't.
    public TeamVaultsModel(
        Func<Task<ITeamCalls>> calls,
        TimeProvider? time = null,
        Func<Task<IReadOnlyList<VaultTeam>>>? memberships = null)
    {
        ArgumentNullException.ThrowIfNull(calls);
        _memberships = memberships;
        _calls = calls;
        _time = time ?? TimeProvider.System;
    }

    public event EventHandler? Changed;

    public IReadOnlyList<VaultTeam> Teams { get; private set; } = [];

    // The teams whose vaults have a place to show: one to pick, or a second one to make.
    public IReadOnlyList<VaultTeam> Offered => [.. Teams.Where(team => Offers(team.Id))];

    public IReadOnlyList<VaultTeam> TeamsToMakeIn => [.. Teams.Where(team => CanMake(team.Id))];

    public bool Offers(string team) => _lists.TryGetValue(team, out var list) && (CanMake(team) || list.Vaults.Count > 1);

    // The server makes vaults only for people with a seat, and its list doesn't say so.
    public bool CanMake(string team) => _lists.TryGetValue(team, out var list) && list.CanMake && !IsPaused(team)
        && People(team).FirstOrDefault(person => person.Person.IsSelf)?.HasSeat != false;

    // The plan ended: people can still be taken out, leave and delete, and the server refuses every other change.
    public bool IsPaused(string team) => _paused.Contains(team);

    // How many vaults the team has when that is the most it can have.
    public int? ReachedLimit(string team) =>
        List(team) is { CanMake: false, Limit: { } limit } list && list.Vaults.Count >= limit ? list.Vaults.Count : null;

    public TeamVaultList? List(string team) => _lists.GetValueOrDefault(team);

    public TeamVault? Vault(string team, string vault) => List(team)?.Vaults.FirstOrDefault(each => each.Id == vault);

    // What the lists call each of the team's vaults, by id: a number tells two of one name apart.
    public IReadOnlyDictionary<string, string?> Titles(string team) => TeamVaultNames.Of(List(team)?.Vaults ?? []);

    // Only for a team known to have vaults: another one may be on a server that has none.
    public CoreError? FailureOf(string team) =>
        !_lists.ContainsKey(team) && _withVaults.Contains(team) ? _failures.GetValueOrDefault(team) : null;

    // False while the team's member list isn't read, when People has only those a vault names.
    public bool KnowsPeople(string team) => List(team)?.TeamPeople is not null;

    // Everyone in the team, by name, whether or not they share a vault with this account.
    public IReadOnlyList<TeamPerson> People(string team)
    {
        if (List(team) is not { } list)
        {
            return [];
        }

        return
        [
            .. (list.TeamPeople ?? PeopleOf(list.Vaults))
                .OrderBy(person => VaultPeople.NameOf(person.Person) is null)
                .ThenBy(person => VaultPeople.NameOf(person.Person), StringComparer.CurrentCultureIgnoreCase)
                .ThenBy(person => person.Person.Account, StringComparer.Ordinal),
        ];
    }

    private static List<TeamPerson> PeopleOf(IReadOnlyList<TeamVault> vaults)
    {
        var found = new Dictionary<string, TeamPerson>(StringComparer.Ordinal);
        foreach (var vault in vaults)
        {
            foreach (var member in vault.People)
            {
                if (vault.IsFirst || !found.ContainsKey(member.Person.Account))
                {
                    // The first vault's roles are the team's, and so is the owner's in each.
                    TeamRole? role = vault.IsFirst || member.Role == TeamRole.Owner ? member.Role : null;
                    found[member.Person.Account] = new TeamPerson(member.Person, role, member.HasSeat);
                }
            }
        }

        return [.. found.Values];
    }

    // Null for a team without vaults.
    public async Task<TeamVaultList?> LoadAsync(string team)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        var read = _reads.GetValueOrDefault(team) + 1;
        _reads[team] = read;
        _readAt[team] = _time.GetUtcNow();
        var signIn = _signIn;
        bool Newest() => signIn == _signIn && _reads.GetValueOrDefault(team) == read;
        TeamVaultList? list;
        try
        {
            list = await (await _calls().ConfigureAwait(true)).GetTeamVaultsAsync(team).ConfigureAwait(true);
        }
        catch (TableProException exception) when (exception.Code == "sync.not_found")
        {
            list = null;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (Newest())
            {
                _failures[team] = error;
                Changed?.Invoke(this, EventArgs.Empty);
            }

            throw;
        }

        if (signIn != _signIn)
        {
            return null;
        }

        if (Newest())
        {
            _failures.Remove(team);
            if (list is null)
            {
                _lists.Remove(team);
            }
            else
            {
                _lists[team] = list;
            }

            Changed?.Invoke(this, EventArgs.Empty);
        }

        return list;
    }

    // Reads which teams the account is in. A failure leaves the ones Team Library names, and the next visit asks again.
    public async Task ReadMembershipsAsync()
    {
        if (_memberships is null || (_memberOfAt is { } at && _time.GetUtcNow() - at < ReadInterval))
        {
            return;
        }

        _memberOfAt = _time.GetUtcNow();
        var signIn = _signIn;
        try
        {
            var teams = await _memberships().ConfigureAwait(true);
            if (signIn == _signIn)
            {
                _memberOf = teams;
                if (_following)
                {
                    Follow(_views);
                }
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            if (signIn == _signIn)
            {
                _memberOfAt = null;
            }
        }
    }

    // The library's teams as it read them last; null while signed out or without a plan.
    public void Follow(IReadOnlyList<TeamView>? scopes)
    {
        if (scopes is null)
        {
            if (_following || _memberOfAt is not null)
            {
                Forget();
            }

            return;
        }

        _following = true;
        _views = scopes;
        var named = scopes.GroupBy(scope => scope.VaultOf ?? scope.TeamId, StringComparer.Ordinal)
            .Select(group => new VaultTeam(group.Key, NameOf(group.Key, group)))
            .ToList();
        Teams = [.. named
            .Concat(_memberOf.Where(team => named.All(each => each.Id != team.Id)))
            .OrderBy(team => team.Name, StringComparer.CurrentCultureIgnoreCase)
            .ThenBy(team => team.Id, StringComparer.Ordinal)];
        foreach (var gone in _lists.Keys.Where(id => Teams.All(team => team.Id != id)).ToList())
        {
            _lists.Remove(gone);
            _readAt.Remove(gone);
        }

        var paused = scopes.Where(scope => scope.Paused).Select(scope => scope.VaultOf ?? scope.TeamId)
            .ToHashSet(StringComparer.Ordinal);
        var pausedChanged = !_paused.SetEquals(paused);
        _paused.Clear();
        _paused.UnionWith(paused);
        _withVaults.Clear();
        _withVaults.UnionWith(scopes.Select(scope => scope.VaultOf).OfType<string>());

        // Someone was added, taken out or a vault renamed: that is news at once, and the rest waits its turn.
        var now = string.Join('\n', scopes.Select(scope => $"{scope.TeamId}\t{scope.Name}"));
        var news = now != _scopes;
        _scopes = now;
        foreach (var team in Teams)
        {
            if (news || !_readAt.TryGetValue(team.Id, out var at) || _time.GetUtcNow() - at >= ReadInterval)
            {
                _ = ReadAsync(team.Id);
            }
        }

        if (pausedChanged)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // A later vault can come first, and it doesn't know its team's name.
    private string? NameOf(string team, IEnumerable<TeamView> scopes) =>
        scopes.OrderBy(scope => scope.TeamId != team).Select(scope => scope.TeamName).FirstOrDefault(name => name is not null)
            ?? _memberOf.FirstOrDefault(each => each.Id == team)?.Name;

    // The failure is kept for the page; the next sync event reads again.
    private async Task ReadAsync(string team)
    {
        try
        {
            await LoadAsync(team).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            _readAt.Remove(team);
        }
    }

    private void Forget()
    {
        _signIn++;
        _following = false;
        _views = [];
        _memberOf = [];
        _memberOfAt = null;
        _scopes = string.Empty;
        Teams = [];
        _lists.Clear();
        _failures.Clear();
        _readAt.Clear();
        _paused.Clear();
        _withVaults.Clear();
        Changed?.Invoke(this, EventArgs.Empty);
    }
}
