using TablePro.Interop;

namespace TablePro.App.Model;

// The core's vault calls (core ADR 0160, 0163).
public interface IVaultCalls
{
    Task<TeamVaultList> GetTeamVaultsAsync(string team);

    // owner as shown here, who gets the vault's key too. Null when the list didn't load.
    Task<string> MakeVaultAsync(string team, string name, VaultPerson? owner);

    Task RenameVaultAsync(string vault, string name);

    Task PutVaultPersonAsync(string vault, VaultPerson person, TeamRole role);

    Task<VaultRemovalRisk?> GetVaultRemovalRiskAsync(string vault, string account);

    Task RemoveVaultPersonAsync(string vault, string account, bool knowing);

    Task<bool> OnlyThisAccountHasVaultKeyAsync(string vault);

    Task DeleteVaultAsync(string vault);

    Task<VaultKey?> GetVaultKeyAsync(string vault);

    Task<VaultKey> RequestVaultKeyAsync(string vault, VaultPerson? owner);
}
