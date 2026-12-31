using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

internal interface IShell
{
    void NewConnection();

    // A new connection the form opens on, filled from a pasted URL.
    void NewConnection(ConnectionDraft draft);

    void EditConnection(SavedConnection connection);

    void Connect(SavedConnection connection);

    // A team's copy, which this computer never saves.
    void Connect(TeamConnectionRow row);

    // An owner's, admin's or editor's edit of a team's copy, which goes to the team.
    void EditTeamConnection(TeamConnectionRow row);

    Task OpenFileAsync();

    Task ImportAsync();

    Task ImportFromAppAsync();

    Task OpenSampleAsync();

    void ShowSettings();

    void ShowKeyboardShortcuts();

    // Settings > Sync > End-to-end encryption, which leads back to Settings.
    void ShowAccountKeys();

    // Settings > Sync > Team keys, which leads back to Settings.
    void ShowTeamKeys();

    // A vault's own page, which leads back to Team keys.
    void ShowVault(VaultTeam team, string vault);

    // Settings > Sync > Review, the changes waiting for approval, which leads back to Settings.
    void ShowSyncApprovals();

    // Asks what a close asks, then has Windows install the update the check found and restart the app.
    Task InstallUpdateAsync();

    // The paid-feature gate's dialog: false once it showed what the feature needs (docs/decisions/0023).
    Task<bool> RequirePlanAsync(string feature);

    // Help > Support TablePro's dialog, its links counted for the place it was opened from.
    Task ShowSupportAsync(SupportReferrer referrer);
}
