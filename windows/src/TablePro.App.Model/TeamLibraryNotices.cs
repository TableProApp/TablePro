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
    public const string NotReady = "sync.team_library.not_ready";
    public const string ServerTooOld = "sync.server_too_old";

    // The edits stay on this computer until someone acts, so a later pass alone never sends them.
    public static bool Holds(string? code) =>
        code is NoTeamKey or NotConfirmed or RotationDue or SealingUndone or ServerTooOld;

    // Three of the codes mean something else outside a problem: the passwords a publish left out, or TablePro Sync as a
    // whole. Null for a code the general wording covers.
    public static string? TextKey(string code) => code switch
    {
        NotConfirmed => "TeamProblem_NotConfirmed",
        RotationDue => "TeamProblem_RotationDue",
        ServerTooOld => "TeamProblem_ServerTooOld",
        _ => null,
    };
}

public static class TeamEncryptions
{
    // The team key opens the library here, or did before the server went back on it.
    public static bool IsEncrypted(TeamEncryption? encryption) => encryption?.State
        is TeamEncryptionState.Sealing or TeamEncryptionState.Sealed or TeamEncryptionState.Undone
        or TeamEncryptionState.ServerTooOld;

    // Accepting someone's keys counts for every team they share with this account, so one encrypted team is enough.
    public static bool KeysOpenALibrary(IEnumerable<TeamView> teams)
    {
        ArgumentNullException.ThrowIfNull(teams);
        return teams.Any(team => IsEncrypted(team.Encryption));
    }
}

// Why a team's items are missing or its edits wait, where the items show.
public enum TeamLibraryNotice
{
    ServerTooOld,
    Undone,
    UndoneOwner,
    SignIn,

    // The account has no keys at all, so no one can confirm it yet.
    SetUpKeys,
    ApproveComputer,
    WaitingForConfirmation,
    NoTeamKey,
    NoTeamKeyOwner,
    RestartHeld,
    RotationDue,
    RotationDueManager,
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
    public static TeamLibraryNotice? Of(TeamView team, KeyState? keys)
    {
        ArgumentNullException.ThrowIfNull(team);
        var isOwner = team.Role == TeamRole.Owner;
        var managesKeys = team.Role is TeamRole.Owner or TeamRole.Admin;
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
            TeamAccess.ApprovalNeeded or TeamAccess.WaitingForConfirmation when keys is KeyState.NoKeys =>
                TeamLibraryNotice.SetUpKeys,
            TeamAccess.NoTeamKey when isOwner && keys is KeyState.NoKeys => TeamLibraryNotice.SetUpKeys,
            TeamAccess.ApprovalNeeded => TeamLibraryNotice.ApproveComputer,
            TeamAccess.WaitingForConfirmation => TeamLibraryNotice.WaitingForConfirmation,
            TeamAccess.NoTeamKey => isOwner ? TeamLibraryNotice.NoTeamKeyOwner : TeamLibraryNotice.NoTeamKey,
            TeamAccess.RestartHeld => TeamLibraryNotice.RestartHeld,
            TeamAccess.RotationDue => managesKeys ? TeamLibraryNotice.RotationDueManager : TeamLibraryNotice.RotationDue,
            _ => null,
        };
    }

    public static TeamLibraryNoticeAction ActionOf(TeamLibraryNotice notice) => notice switch
    {
        TeamLibraryNotice.SignIn => TeamLibraryNoticeAction.SignIn,
        TeamLibraryNotice.WaitingForConfirmation => TeamLibraryNoticeAction.ShowWords,
        TeamLibraryNotice.SetUpKeys or TeamLibraryNotice.ApproveComputer => TeamLibraryNoticeAction.OpenAccountKeys,
        TeamLibraryNotice.UndoneOwner or TeamLibraryNotice.NoTeamKeyOwner or TeamLibraryNotice.RestartHeld
            or TeamLibraryNotice.RotationDueManager => TeamLibraryNoticeAction.OpenTeamKeys,
        _ => TeamLibraryNoticeAction.None,
    };

    // A due rotation shows every item, so the Connections page keeps quiet about it.
    public static bool ShowsOnConnections(TeamLibraryNotice notice) =>
        notice is not (TeamLibraryNotice.RotationDue or TeamLibraryNotice.RotationDueManager);
}

// A team's notice as the Connections page lists it.
public sealed record TeamNoticeRow(string Team, string? TeamName, TeamLibraryNotice Notice);
