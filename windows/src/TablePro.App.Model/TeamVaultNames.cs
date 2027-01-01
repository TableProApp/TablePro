using TablePro.Interop;

namespace TablePro.App.Model;

// A vault as the lists show it. The core lists each vault as a team of its own, the first one under the team's own id
// (core ADR 0160).
public sealed record TeamVaultRow(string Id, string Title, bool TakesChanges);

public static class TeamVaultNames
{
    // Without a second vault a team is what it was before vaults: one library, under the team's name.
    public static bool Any(IReadOnlyList<TeamLibraryTeam> teams)
    {
        ArgumentNullException.ThrowIfNull(teams);
        return teams.Any(team => team.VaultOf is not null);
    }

    // What each row and every question call it: its name, a number while another in its team has that name too, and its
    // team once the lists hold several. The number goes by the id, so every computer gives the same one.
    public static IReadOnlyDictionary<string, string?> Of(IReadOnlyList<TeamLibraryTeam> teams)
    {
        ArgumentNullException.ThrowIfNull(teams);
        if (!Any(teams))
        {
            return teams.ToDictionary(team => team.TeamId, team => team.Name, StringComparer.Ordinal);
        }

        var titles = new Dictionary<string, string?>(StringComparer.Ordinal);
        var groups = teams.GroupBy(team => team.VaultOf ?? team.TeamId, StringComparer.Ordinal).ToList();
        foreach (var group in groups)
        {
            var teamName = teams.FirstOrDefault(team => team.TeamId == group.Key)?.Name ?? group.First().Name;
            var names = Numbered(group.Select(vault =>
                (vault.TeamId, Text(vault.VaultName) ?? Text(teamName), vault.VaultOf is null)));
            foreach (var (vault, name) in names)
            {
                titles[vault] = groups.Count > 1 && name is not null && Text(teamName) is { } team && team != name
                    ? $"{name}, {team}"
                    : name;
            }
        }

        return titles;
    }

    // The vaults as the server lists them for one team, by the same rule.
    public static IReadOnlyDictionary<string, string?> Of(IReadOnlyList<TeamVault> vaults)
    {
        ArgumentNullException.ThrowIfNull(vaults);
        return Numbered(vaults.Select(vault => (vault.Id, Text(vault.Name), vault.IsFirst)));
    }

    private static Dictionary<string, string?> Numbered(IEnumerable<(string Id, string? Name, bool IsFirst)> vaults)
    {
        var all = vaults.OrderByDescending(vault => vault.IsFirst).ThenBy(vault => vault.Id, StringComparer.Ordinal).ToList();
        var taken = all.Select(vault => vault.Name).OfType<string>().ToHashSet(StringComparer.InvariantCultureIgnoreCase);
        var given = new HashSet<string>(StringComparer.InvariantCultureIgnoreCase);
        var titles = new Dictionary<string, string?>(StringComparer.Ordinal);
        foreach (var vault in all)
        {
            var name = vault.Name;
            if (name is not null && !given.Add(name))
            {
                name = Next(name, taken);
                taken.Add(name);
            }

            titles[vault.Id] = name;
        }

        return titles;
    }

    private static string Next(string name, HashSet<string> taken)
    {
        var number = 2;
        while (taken.Contains($"{name} ({number})"))
        {
            number++;
        }

        return $"{name} ({number})";
    }

    private static string? Text(string? name) => string.IsNullOrWhiteSpace(name) ? null : name;
}
