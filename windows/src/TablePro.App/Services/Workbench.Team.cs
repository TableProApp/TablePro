using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

internal sealed partial class Workbench
{
    private TeamRowLogins? _teamRows;

    // How a team row connects: read from Team Library at each connect, asked about before it uses this computer's
    // credentials, with the approvals in local-use-approvals.json.
    public ITeamRowLogins TeamRows => _teamRows ??= new TeamRowLogins(this);

    // The approvals of rows the team no longer lists go with them, once a read of every team answered. A team that may
    // miss items still has its rows, and an approval names no team, so all of them wait until every team shows its own.
    private void ForgetGoneTeamRows(TeamLibraryModel library)
    {
        TableMemories.ForgetGoneTeamRows(library);
        if (library.LoadFailure is null && library.Owner is not null && !library.Teams.Any(TeamEncryptions.MayMissItems))
        {
            (_teamRows ??= new TeamRowLogins(this)).Approvals.Retain([.. library.Connections.Select(row => row.Id)]);
        }
    }

    private sealed class TeamRowLogins : ITeamRowLogins
    {
        private readonly Workbench _workbench;

        public TeamRowLogins(Workbench workbench)
        {
            _workbench = workbench;
            Approvals = new LocalUseApprovals(Path.Combine(workbench.Folder, "local-use-approvals.json"));
            Consent = new LocalUseConsent(Approvals);
        }

        public LocalUseApprovals Approvals { get; }

        public LocalUseConsent Consent { get; }

        // A restore can run before the first read of the teams has answered.
        public async Task<TeamConnectionRow?> FindAsync(SessionTeamRow row)
        {
            if (!_workbench.TeamLibraryAvailable)
            {
                return null;
            }

            var library = _workbench.TeamLibrary;
            if (library.Connection(row) is { } shown)
            {
                return shown;
            }

            await library.RefreshAsync().ConfigureAwait(true);
            return library.Connection(row);
        }

        public IReadOnlyList<LocalUse> LocalUses(TeamConnectionRow row) => _workbench.Core.SharedRowLocalUses(row.Copy);

        public Task<ConnectionSecrets?> SecretsAsync(TeamConnectionRow row) => _workbench.TeamLibrary.SecretsAsync(row);
    }
}
