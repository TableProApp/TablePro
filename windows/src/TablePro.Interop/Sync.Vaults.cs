namespace TablePro.Interop;

public sealed record VaultPerson(string Account, string? Name, string? Email, bool IsSelf)
{
    internal Native.ShownAsInfo ToNativeShownAs() => new ShownAs(Name, Email).ToNative();
}

// Without a seat the vault is closed to them, and their role stays.
public sealed record VaultMember(VaultPerson Person, TeamRole Role, bool HasSeat, bool HasKeys);

// Role is the one in the team, null when this version doesn't know it.
public sealed record TeamPerson(VaultPerson Person, TeamRole? Role, bool HasSeat);

// Role is null for a team owner or admin who isn't in the vault and only sees its name and people. A team's first vault
// has the team's id and roles, and can't be deleted.
public sealed record TeamVault(
    string Id,
    string Name,
    bool IsFirst,
    TeamRole? Role,
    IReadOnlyList<VaultMember> People,
    bool CanDelete);

// Limit counts the first vault too. TeamPeople is null when the team's member list couldn't be read.
public sealed record TeamVaultList(
    IReadOnlyList<TeamVault> Vaults,
    int? Limit,
    bool CanMake,
    IReadOnlyList<TeamPerson>? TeamPeople);

// This computer lacks the vault's key, so taking the person out may lose what is in the vault. Confirmers still have the
// key and may confirm this account first, the person being taken out among them.
public sealed record VaultRemovalRisk(IReadOnlyList<VaultPerson> Confirmers);

// What a vault's page says about its key on this computer, and who can move it on (core ADR 0163).
public abstract record VaultKey
{
    private VaultKey()
    {
    }

    public sealed record Reading : VaultKey;

    public sealed record NoKey(VaultPerson By) : VaultKey;

    // This computer was asked to start the key, and does once the wait ends.
    public sealed record Starting(VaultKeyWait Wait) : VaultKey;

    public sealed record Unconfirmed(VaultKeyEnd Ends) : VaultKey;

    // The new words of the person are compared first, never only accepted: a server can make a key up.
    public sealed record KeysChanged(VaultPerson Person) : VaultKey;

    public sealed record WordsDiffer(VaultPerson Person) : VaultKey;

    public sealed record Refused(VaultKeyEnd Ends) : VaultKey;

    public sealed record Held(VaultKeyEnd? NewcomersWait) : VaultKey;

    // The team keys call says why.
    public sealed record Stopped : VaultKey;
}

public abstract record VaultKeyWait
{
    private VaultKeyWait()
    {
    }

    public sealed record Pass : VaultKeyWait;

    public sealed record CompareOwner(VaultPerson Owner) : VaultKeyWait;

    public sealed record OwnerKeysChanged(VaultPerson Owner) : VaultKeyWait;

    public sealed record OwnerWordsDiffer(VaultPerson Owner) : VaultKeyWait;

    public sealed record OwnerKeys(VaultPerson Owner) : VaultKeyWait;

    public sealed record OwnerUnknown : VaultKeyWait;
}

// What comes next for a key this account can't take, or that someone new might not. The core's enum of the same cases
// says who does what in each.
public abstract record VaultKeyEnd
{
    private VaultKeyEnd()
    {
    }

    public sealed record Opens(IReadOnlyList<VaultPerson> People) : VaultKeyEnd;

    public sealed record SettleAlert(VaultPerson Person) : VaultKeyEnd;

    public sealed record ConfirmFirst(IReadOnlyList<VaultPerson> People) : VaultKeyEnd;

    public sealed record OwnerSetsUpKeys(VaultPerson Owner, IReadOnlyList<VaultPerson> By) : VaultKeyEnd;

    public sealed record Confirm(VaultPerson Person, IReadOnlyList<VaultPerson> By) : VaultKeyEnd;

    public sealed record MakeAdmin(IReadOnlyList<VaultPerson> People, VaultKeyElse Otherwise) : VaultKeyEnd;

    public sealed record Compare(VaultPerson With) : VaultKeyEnd;

    public sealed record HolderSigns(IReadOnlyList<VaultPerson> People, VaultKeyElse Otherwise) : VaultKeyEnd;

    public sealed record AddBack(VaultPerson Person) : VaultKeyEnd;

    public sealed record KeyLost : VaultKeyEnd;
}

// What the Owner does when nothing comes of the people an ending names.
public abstract record VaultKeyElse
{
    private VaultKeyElse()
    {
    }

    public sealed record AddBack(VaultPerson Person) : VaultKeyElse;

    // One of those computers opened the vault before, so all of them are checked first.
    public sealed record DeleteOnceRefused : VaultKeyElse;

    public sealed record Delete : VaultKeyElse;
}

public sealed partial class TableProSync
{
    // sync.not_found from a server that keeps vaults closed to the team.
    public async Task<TeamVaultList> GetTeamVaultsAsync(string team)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        return Mapping.Vaults(await CoreCall.RunAsync(() => _service.TeamVaults(team)).ConfigureAwait(false));
    }

    // The new vault's id. The same name gives the same vault after a lost answer. owner as shown, null when unknown.
    public Task<string> MakeVaultAsync(string team, string name, VaultPerson? owner)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        ArgumentException.ThrowIfNullOrEmpty(name);
        return CoreCall.RunAsync(() => _service.MakeVault(team, name, owner?.ToNativeShownAs()));
    }

    public Task RenameVaultAsync(string vault, string name)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentException.ThrowIfNullOrEmpty(name);
        return CoreCall.RunAsync(() => _service.RenameVault(vault, name));
    }

    // Adds someone of the team, or changes their role.
    public Task PutVaultPersonAsync(string vault, VaultPerson person, TeamRole role)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentNullException.ThrowIfNull(person);
        var native = Mapping.Role(role);
        var shownAs = person.ToNativeShownAs();
        return CoreCall.RunAsync(() => _service.PutVaultPerson(vault, person.Account, native, shownAs));
    }

    public async Task<VaultRemovalRisk?> GetVaultRemovalRiskAsync(string vault, string account)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentException.ThrowIfNullOrEmpty(account);
        var risk = await CoreCall.RunAsync(() => _service.VaultRemovalRisk(vault, account)).ConfigureAwait(false);
        return risk is null ? null : new VaultRemovalRisk([.. risk.Confirmers.Select(Mapping.Person)]);
    }

    // Takes someone out, or this account when it leaves. sync.vault_key_at_risk unless knowing, which is true only once
    // the person read the warning.
    public Task RemoveVaultPersonAsync(string vault, string account, bool knowing)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentException.ThrowIfNullOrEmpty(account);
        return CoreCall.RunAsync(() => _service.RemoveVaultPerson(vault, account, knowing));
    }

    public Task<bool> OnlyThisAccountHasVaultKeyAsync(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        return CoreCall.RunAsync(() => _service.OnlyThisAccountHasVaultKey(vault));
    }

    // For good. Asks for a step-up first.
    public Task DeleteVaultAsync(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        return CoreCall.RunAsync(() => _service.DeleteVault(vault));
    }

    // Null for a team's first vault, whose key is the team's.
    public async Task<VaultKey?> GetVaultKeyAsync(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        var key = await CoreCall.RunAsync(() => _service.VaultKey(vault)).ConfigureAwait(false);
        return key is null ? null : Mapping.Key(key);
    }

    public async Task<VaultKey> RequestVaultKeyAsync(string vault, VaultPerson? owner)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        return Mapping.Key(await CoreCall.RunAsync(() => _service.RequestVaultKey(vault, owner?.ToNativeShownAs()))
            .ConfigureAwait(false));
    }
}
