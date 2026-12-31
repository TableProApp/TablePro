using TablePro.Interop;

namespace TablePro.App.Model;

public sealed record VaultDraftEntry(VaultPerson Person, TeamRole Role, CoreError? Refusal = null);

// The people a dialog is about to put in a vault, each with what they may do in it.
public sealed class VaultDraft(bool usesTeamRoles = false)
{
    // The server counts Unicode scalars, after it drops control and format characters.
    public const int NameLimit = 100;

    private readonly List<VaultDraftEntry> _entries = [];

    public static IReadOnlyList<TeamRole> Roles { get; } = [TeamRole.Admin, TeamRole.Editor, TeamRole.Member];

    // A team's first vault takes someone with their role in the team and no other.
    public bool UsesTeamRoles { get; } = usesTeamRoles;

    public IReadOnlyList<VaultDraftEntry> Entries => _entries;

    public static bool IsName(string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        var typed = name.Trim();
        return typed.Length > 0 && typed.EnumerateRunes().Count() <= NameLimit;
    }

    // Whoever may still be picked. Someone without a seat can't be added (core ADR 0160).
    public IReadOnlyList<TeamPerson> Choices(IReadOnlyList<TeamPerson> candidates)
    {
        ArgumentNullException.ThrowIfNull(candidates);
        return
        [
            .. candidates.Where(person => person is { HasSeat: true, Person.IsSelf: false }
                && person.Role != TeamRole.Owner
                && (!UsesTeamRoles || person.Role is not null)
                && _entries.All(entry => entry.Person.Account != person.Person.Account)),
        ];
    }

    public void Add(IReadOnlyList<TeamPerson> people)
    {
        ArgumentNullException.ThrowIfNull(people);
        _entries.AddRange(people
            .Where(person => _entries.All(entry => entry.Person.Account != person.Person.Account))
            .Select(person => new VaultDraftEntry(
                person.Person,
                UsesTeamRoles ? person.Role ?? TeamRole.Member : TeamRole.Member)));
    }

    public void SetRole(string account, TeamRole role) => Change(account, entry => entry with { Role = role });

    public void Remove(string account) => _entries.RemoveAll(entry => entry.Person.Account == account);

    public void Clear() => _entries.Clear();

    // A role that changed on the web since the person was picked, which the first vault refused.
    public void ReadTeamRoles(IReadOnlyList<TeamPerson> candidates)
    {
        ArgumentNullException.ThrowIfNull(candidates);
        foreach (var person in UsesTeamRoles ? candidates : [])
        {
            if (person.Role is { } role)
            {
                SetRole(person.Person.Account, role);
            }
        }
    }

    // One at a time, as the server takes them. Whoever went in leaves the draft, so trying again sends only the rest. True
    // once everyone is in.
    public async Task<bool> PutPeopleAsync(string vault, Func<Task<ITeamCalls>> calls)
    {
        ArgumentNullException.ThrowIfNull(calls);
        foreach (var entry in _entries.ToList())
        {
            var account = entry.Person.Account;
            try
            {
                await (await calls().ConfigureAwait(true)).PutVaultPersonAsync(vault, entry.Person, entry.Role)
                    .ConfigureAwait(true);
                Remove(account);
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
            {
                Change(account, refused => refused with { Refusal = error });
            }
        }

        return _entries.Count == 0;
    }

    private void Change(string account, Func<VaultDraftEntry, VaultDraftEntry> change)
    {
        var index = _entries.FindIndex(entry => entry.Person.Account == account);
        if (index >= 0)
        {
            _entries[index] = change(_entries[index]);
        }
    }
}
