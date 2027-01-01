using TablePro.Interop;

namespace TablePro.App.Model.Tests;

internal sealed partial class FakeTeamCalls
{
    // Null while the server keeps vaults closed.
    public TeamVaultList? Vaults { get; set; }

    public VaultKey? VaultKey { get; set; }

    public VaultRemovalRisk? RemovalRisk { get; set; }

    public bool OnlyHolder { get; set; }

    // Holds a read of the vaults until it is set.
    public TaskCompletionSource? VaultsGate { get; set; }

    // Whoever the server refuses to add.
    public Dictionary<string, CoreError> Refuses { get; } = new(StringComparer.Ordinal);

    // What a change of the vaults leaves the list at.
    public Action? VaultChanges { get; set; }

    public async Task<TeamVaultList> GetTeamVaultsAsync(string team)
    {
        var list = Vaults;
        await Answer($"vaults {team}", true).ConfigureAwait(true);
        if (VaultsGate is { } gate)
        {
            await gate.Task.ConfigureAwait(true);
        }

        return list ?? throw new TableProException(SyncErrors.Of("sync.not_found"));
    }

    public Task<string> MakeVaultAsync(string team, string name, VaultPerson? owner) =>
        Change($"make-vault {team} {name} {owner?.Name}", "vault_new");

    public Task RenameVaultAsync(string vault, string name) => Change($"rename-vault {vault} {name}", true);

    public Task PutVaultPersonAsync(string vault, VaultPerson person, TeamRole role) =>
        Refuses.TryGetValue(person.Account, out var error)
            ? Task.FromException(new TableProException(error))
            : Change($"put-person {vault} {person.Account} {role}", true);

    public Task<VaultRemovalRisk?> GetVaultRemovalRiskAsync(string vault, string account) =>
        Answer($"removal-risk {vault} {account}", RemovalRisk);

    public Task RemoveVaultPersonAsync(string vault, string account, bool knowing) =>
        Change($"remove-person {vault} {account} {knowing}", true);

    public Task<bool> OnlyThisAccountHasVaultKeyAsync(string vault) => Answer($"only-holder {vault}", OnlyHolder);

    public Task DeleteVaultAsync(string vault) => Change($"delete-vault {vault}", true);

    public Task<VaultKey?> GetVaultKeyAsync(string vault) => Answer($"vault-key {vault}", VaultKey);

    public Task<VaultKey> RequestVaultKeyAsync(string vault, VaultPerson? owner) =>
        Change<VaultKey>($"request-key {vault} {owner?.Name}", new VaultKey.Starting(new VaultKeyWait.Pass()));

    private Task<T> Change<T>(string call, T value)
    {
        var answer = Answer(call, value);
        if (answer.IsCompletedSuccessfully)
        {
            VaultChanges?.Invoke();
        }

        return answer;
    }
}

internal static class VaultFixture
{
    public const string Team = "team_acme";
    public const string Shop = "team_shop";

    public static VaultPerson Me { get; } = new("me", "Dat", null, true);

    public static VaultPerson Ana { get; } = new("ana", "Ana", "ana@example.com", false);

    public static VaultPerson Ben { get; } = new("ben", "Ben", null, false);

    public static VaultPerson Cleo { get; } = new("cleo", "Cleo", null, false);

    public static VaultMember Member(VaultPerson person, TeamRole role, bool seat = true, bool keys = true) =>
        new(person, role, seat, keys);

    // Ana owns the team, and this account has the role.
    public static TeamVault Vault(
        TeamRole? role = TeamRole.Admin,
        string id = Shop,
        string name = "Shop",
        bool canDelete = false,
        params VaultMember[] more) => new(
        id,
        name,
        id == Team,
        role,
        [
            .. role is { } mine ? [Member(Me, mine)] : Array.Empty<VaultMember>(),
            .. role == TeamRole.Owner ? [] : new[] { Member(Ana, TeamRole.Owner) },
            .. more,
        ],
        canDelete);

    public static TeamVaultList List(params TeamVault[] vaults) => new(
        vaults,
        20,
        true,
        [
            new TeamPerson(Me, TeamRole.Editor, true),
            new TeamPerson(Cleo, TeamRole.Member, true),
            new TeamPerson(Ana, TeamRole.Owner, true),
            new TeamPerson(Ben, TeamRole.Editor, true),
        ]);

    public static TeamView Scope(string id, string? vaultOf = null, bool paused = false, string name = "Acme") =>
        new(id, name, TeamRole.Editor, true, [], [], [], VaultOf: vaultOf, Paused: paused, TeamName: "Acme");
}
