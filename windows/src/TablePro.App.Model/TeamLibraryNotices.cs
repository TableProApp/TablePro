using TablePro.Interop;

namespace TablePro.App.Model;

// What the core reports for a team it can't sync in full (core ADR 0152, Errors).
public static class TeamProblems
{
    public const string EncryptionOff = "sync.team_library.encryption_off";
    public const string NoTeamKey = "sync.team_library.no_team_key";
    public const string NotConfirmed = "sync.team_library.not_confirmed";
    public const string RotationDue = "sync.team_library.rotation_due";
    public const string SealingUndone = "sync.team_library.sealing_undone";
    public const string EncryptionUnavailable = "sync.team_library.encryption_unavailable";
    public const string NotReady = "sync.team_library.not_ready";

    // The server keeps asking for items that are already encrypted, so only Resume starts that conversion again.
    public const string ConversionStalled = "sync.team_library.conversion_stalled";

    // The server calls the team encrypted and still holds items that aren't. Only a new turn on tries again.
    public const string LeftInTheClear = "sync.team_library.left_in_the_clear";
    public const string KeyStopped = "sync.team_library.key_stopped";
    public const string KeyEnded = "sync.team_library.key_ended";
    public const string UpdateNeeded = "sync.team_library.update_needed";
    // The team's copy of an edited item is under an older key this computer can't reach.
    public const string ItemUnreadable = "sync.team_library.item_unreadable";
    public const string SeatRequired = "sync.seat_required";
    public const string ServerTooOld = "sync.server_too_old";

    // The edits stay on this computer until someone acts, so a later pass alone never sends them.
    public static bool Holds(string? code) =>
        code is EncryptionOff or NoTeamKey or NotConfirmed or RotationDue or SealingUndone or ServerTooOld or KeyStopped
            or KeyEnded or UpdateNeeded or ItemUnreadable;

    // These say themselves where the edits stay, and after an ended key nothing ends the wait.
    public static bool SaysWhereEditsStay(string? code) =>
        code is KeyStopped or KeyEnded or UpdateNeeded or "sync.license_expired";

    // The rest of a conversion's failures the core tries again by itself.
    public static bool WaitsForTheOwner(string? code) => code is ConversionStalled or LeftInTheClear;

    // Four of the codes mean something else outside a problem: a first publish refused, the passwords a publish left out,
    // or TablePro Sync as a whole. Null for a code the general wording covers.
    public static string? TextKey(string code) => code switch
    {
        EncryptionOff => "TeamProblem_EncryptionOff",
        NotConfirmed => "TeamProblem_NotConfirmed",
        RotationDue => "TeamProblem_RotationDue",
        ServerTooOld => "TeamProblem_ServerTooOld",
        _ => null,
    };

    // Why something waits that TablePro tries again by itself, where the code's own words tell the person to. Null for a
    // code whose words fit a wait.
    public static string? WaitKey(string code) => code switch
    {
        "sync.network" => "TeamWaits_offline",
        "sync.rate_limited" or "sync.restore_check_unavailable" or "sync.use_dpop_nonce" or "sync.idempotency_in_progress" =>
            "TeamWaits_busy",
        "sync.server" => "TeamWaits_server",
        _ => null,
    };

    // Another computer made the team's first key meanwhile, so whatever waited for it goes on.
    public static bool KeysExist(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Sync is SyncFailure.Rejected { Code: "create_only" };
    }
}

public static class TeamEncryptions
{
    // The team key opens the library here, or did before the server went back on it.
    public static bool IsEncrypted(TeamEncryption? encryption) => encryption?.State
        is TeamEncryptionState.Sealing or TeamEncryptionState.Sealed or TeamEncryptionState.Undone
        or TeamEncryptionState.ServerTooOld;

    // The team may have items this computer can't open now, so an empty list says nothing about what the team holds. The
    // core always says why, so no access yet means it lists what it has. WaitingItems are
    // missing or out of date whatever the access.
    public static bool MayMissItems(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        return team.WaitingItems > 0
            || (IsEncrypted(team.Encryption)
                && team.Access is not (null or TeamAccess.Ready or TeamAccess.RotationDue or TeamAccess.RotationBlocked));
    }

    // Accepting someone's keys counts for every team they share with this account, so one encrypted team is enough.
    public static bool KeysOpenALibrary(IEnumerable<TeamView> teams)
    {
        ArgumentNullException.ThrowIfNull(teams);
        return teams.Any(team => IsEncrypted(team.Encryption));
    }

    // Accepting on a computer that can't share the team key is a pin, and hands nothing over by itself.
    public static UncomparedRisk RiskOf(IEnumerable<TeamView> teams, bool sharesKey) =>
        KeysOpenALibrary(teams) ? UncomparedRisk.Library
        : sharesKey ? UncomparedRisk.Passwords
        : UncomparedRisk.Trust;
}

// What keys accepted without comparing may open for someone who stands in for a teammate.
public enum UncomparedRisk
{
    Library,
    Passwords,
    Trust,
}

// Why a team's items are missing or its edits wait, where the items show.
public enum TeamLibraryNotice
{
    ServerTooOld,
    Undone,
    UndoneOwner,
    SignIn,

    // The account never set up its own keys, so no one can confirm it yet.
    SetUpKeys,
    ApproveComputer,
    WaitingForConfirmation,
    NoTeamKey,
    NoTeamKeyOwner,

    // A vault after the team's first, whose key its own page asks for.
    NoVaultKey,
    RestartHeld,
    KeyStopped,

    // The next key is there, and it hangs on someone whose words this person has to compare first.
    CompareWords,
    KeyEnded,
    KeyEndedOwner,
    UpdateNeeded,

    // Some items are held back until the owner's computer has encrypted them. Its words count them.
    ItemsWaiting,
    ItemsWaitingOwner,
    RotationDue,

    // The rotation waits for people whose newest keys this version can't read.
    RotationBlocked,
}

public enum TeamLibraryNoticeAction
{
    None,
    SignIn,
    ShowWords,
    OpenAccountKeys,
    OpenTeamKeys,
}

public static class TeamLibraryNotices
{
    // Nothing while the core hasn't said why, as before the server first answered.
    public static TeamLibraryNotice? Of(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        var isOwner = team.Role == TeamRole.Owner;
        var inVault = team.VaultOf is not null;
        switch (team.Encryption?.State)
        {
            case TeamEncryptionState.ServerTooOld:
                return TeamLibraryNotice.ServerTooOld;
            case TeamEncryptionState.Undone:
                return isOwner ? TeamLibraryNotice.UndoneOwner : TeamLibraryNotice.Undone;
        }

        return team.Access switch
        {
            TeamAccess.SignInNeeded => TeamLibraryNotice.SignIn,
            TeamAccess.NoAccountKeys => TeamLibraryNotice.SetUpKeys,
            TeamAccess.ApprovalNeeded => TeamLibraryNotice.ApproveComputer,
            TeamAccess.WaitingForConfirmation => TeamLibraryNotice.WaitingForConfirmation,
            TeamAccess.NoTeamKey when inVault => TeamLibraryNotice.NoVaultKey,
            TeamAccess.NoTeamKey => isOwner ? TeamLibraryNotice.NoTeamKeyOwner : TeamLibraryNotice.NoTeamKey,
            TeamAccess.RestartHeld => TeamLibraryNotice.RestartHeld,
            TeamAccess.KeyStopped => TeamLibraryNotice.KeyStopped,
            TeamAccess.CompareWords => TeamLibraryNotice.CompareWords,
            TeamAccess.KeyEnded => isOwner && !inVault ? TeamLibraryNotice.KeyEndedOwner : TeamLibraryNotice.KeyEnded,
            TeamAccess.UpdateNeeded => TeamLibraryNotice.UpdateNeeded,
            TeamAccess.RotationBlocked => TeamLibraryNotice.RotationBlocked,
            _ when team.WaitingItems > 0 =>
                isOwner ? TeamLibraryNotice.ItemsWaitingOwner : TeamLibraryNotice.ItemsWaiting,
            TeamAccess.RotationDue => TeamLibraryNotice.RotationDue,
            _ => null,
        };
    }

    public static TeamLibraryNoticeAction ActionOf(TeamLibraryNotice notice) => notice switch
    {
        TeamLibraryNotice.SignIn => TeamLibraryNoticeAction.SignIn,
        TeamLibraryNotice.WaitingForConfirmation => TeamLibraryNoticeAction.ShowWords,
        TeamLibraryNotice.SetUpKeys or TeamLibraryNotice.ApproveComputer => TeamLibraryNoticeAction.OpenAccountKeys,
        // The Team keys page says why a key stopped and whom a rotation waits for, compares words, and looks for newer
        // keys again.
        TeamLibraryNotice.UndoneOwner or TeamLibraryNotice.NoTeamKeyOwner or TeamLibraryNotice.NoVaultKey
            or TeamLibraryNotice.RestartHeld
            or TeamLibraryNotice.KeyStopped or TeamLibraryNotice.CompareWords or TeamLibraryNotice.UpdateNeeded
            or TeamLibraryNotice.RotationBlocked =>
            TeamLibraryNoticeAction.OpenTeamKeys,
        _ => TeamLibraryNoticeAction.None,
    };

    // The team's words name its owner, its admins and the team key, none of which a later vault goes by.
    public static string TextKey(TeamLibraryNotice notice, bool inVault) => notice switch
    {
        TeamLibraryNotice.NoVaultKey => "VaultNotice_NoVaultKey",
        TeamLibraryNotice.WaitingForConfirmation or TeamLibraryNotice.RestartHeld or TeamLibraryNotice.KeyStopped
            or TeamLibraryNotice.CompareWords or TeamLibraryNotice.KeyEnded or TeamLibraryNotice.UpdateNeeded
            or TeamLibraryNotice.RotationBlocked when inVault => "VaultNotice_" + notice,
        _ => "TeamLibraryNotice_" + notice,
    };

    // The title of a notice below its vault's own row, which already has the name.
    public static string VaultTitleKey(TeamLibraryNotice notice) => notice switch
    {
        TeamLibraryNotice.NoVaultKey => "VaultNoticeTitle_NoKey",
        TeamLibraryNotice.SignIn or TeamLibraryNotice.SetUpKeys or TeamLibraryNotice.ApproveComputer
            or TeamLibraryNotice.WaitingForConfirmation => "VaultNoticeTitle_Closed",
        TeamLibraryNotice.ItemsWaiting or TeamLibraryNotice.ItemsWaitingOwner => "VaultNoticeTitle_ItemsMissing",
        _ => "VaultNoticeTitle_ChangesWait",
    };

    // A due rotation shows every item and ends by itself, so the Connections page keeps quiet about it.
    public static bool ShowsOnConnections(TeamLibraryNotice notice) => notice is not TeamLibraryNotice.RotationDue;
}

// A team's notice as the Connections page lists it. WaitingItems is for the words that count them.
public sealed record TeamNoticeRow(
    string Team,
    string? TeamName,
    TeamLibraryNotice Notice,
    int WaitingItems = 0,
    bool InVault = false);
