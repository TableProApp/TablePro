using System.Security.Cryptography;
using System.Text;
using TablePro.Interop;

namespace TablePro.App.Model;

// A team's copy of a connection as the Connections page lists it; this computer never saves it. Id is the id the
// team stores; owners, admins and editors change the team's copy while the plan takes changes.
public sealed record TeamConnectionRow(
    string Team,
    string Id,
    TeamConnectionCopy Copy,
    bool CanWrite,
    string? UpdatedBy,
    DateTimeOffset? UpdatedAt)
{
    public SavedConnection Connection => Copy.Connection;

    public string Name => Connection.Name;

    public SessionTeamRow Origin => new() { Team = Team, Item = Id };

    public bool Is(SessionTeamRow row) =>
        row is not null
        && string.Equals(row.Team, Team, StringComparison.Ordinal)
        && string.Equals(row.Item, Id, StringComparison.OrdinalIgnoreCase);
}

public static class TeamConnections
{
    // A team's copy the team no longer lists, or a team row with Team Library not open here.
    public static CoreError Gone { get; } = new(
        "app.team_row.gone",
        ["app.team_row.gone"],
        "the team no longer lists this connection",
        null,
        null);

    public static IReadOnlyList<TeamConnectionRow> Rows(TeamLibraryTeam team, bool paused = false)
    {
        ArgumentNullException.ThrowIfNull(team);
        return
        [
            .. team.Items
                .Where(item => item.Kind == TeamItemKind.Connection && item.Connection is not null)
                .Select(item => new TeamConnectionRow(
                    team.TeamId,
                    item.Id,
                    item.Connection!,
                    team.CanWrite && !paused,
                    string.IsNullOrWhiteSpace(item.UpdatedBy) ? null : item.UpdatedBy.Trim(),
                    item.UpdatedAt))
                .OrderBy(row => row.Name, StringComparer.CurrentCultureIgnoreCase)
                .ThenBy(row => row.Id, StringComparer.Ordinal),
        ];
    }

    public static bool CanDelete(IReadOnlyList<TeamConnectionRow> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return rows.Count > 0 && rows.All(row => row.CanWrite);
    }

    // The same place as the core seals a team secret for: the server, the account, TLS and every SSH hop.
    public static bool SignsInAlike(TeamConnectionRow left, TeamConnectionRow right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        return string.Equals(left.Copy.Destination, right.Copy.Destination, StringComparison.Ordinal);
    }

    // A digest of where the copy signs in, so an approval holds only for the place it was given for and the file names
    // no host.
    public static string Destination(TeamConnectionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(row.Copy.Destination)));
    }
}
