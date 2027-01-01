namespace TablePro.App.Model;

public sealed record VaultMenuRow(VaultTeam Team, string Vault, string Title);

// The vaults File > Vault leads to, with the team's name once there are several teams, as the lists have it.
public static class VaultMenu
{
    public static IReadOnlyList<VaultMenuRow> Rows(TeamVaultsModel vaults)
    {
        ArgumentNullException.ThrowIfNull(vaults);
        var teams = vaults.Offered;
        return
        [
            .. from team in teams
               let titles = vaults.Titles(team.Id)
               from vault in vaults.List(team.Id)!.Vaults
               let title = titles[vault.Id] ?? vault.Name
               select new VaultMenuRow(
                   team,
                   vault.Id,
                   teams.Count > 1 && !string.IsNullOrWhiteSpace(team.Name) && team.Name != title ? $"{title}, {team.Name}" : title),
        ];
    }
}
