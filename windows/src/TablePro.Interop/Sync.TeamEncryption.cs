namespace TablePro.Interop;

// How far a team's library is encrypted (core ADR 0152). It only moves forward.
public enum TeamEncryptionState
{
    // The server can't encrypt, or keeps turning it on closed for this team.
    Unavailable,
    Off,
    Sealing,
    Sealed,

    // This computer saw the team encrypted and the server now says it isn't.
    Undone,
    ServerTooOld,
}

// RequiredAfter is the date a company server stops taking unencrypted changes, for a team that is Off.
public sealed record TeamEncryption(TeamEncryptionState State, DateTimeOffset? RequiredAfter = null);

// Why this computer has nothing to show or send for a team.
public enum TeamAccess
{
    Ready,
    WaitingForConfirmation,
    NoTeamKey,
    SignInNeeded,
    ApprovalNeeded,

    // The items show and edits wait.
    RotationDue,
    RestartHeld,
}

// What has to be fixed before encryption can start.
public abstract record TeamEncryptionBlocker
{
    private TeamEncryptionBlocker()
    {
    }

    public sealed record NotHolder : TeamEncryptionBlocker;

    public sealed record RotationDue : TeamEncryptionBlocker;

    public sealed record StoppedDevice : TeamEncryptionBlocker;

    public sealed record UnsentEdits(int Count) : TeamEncryptionBlocker;

    public sealed record OpenConflicts(int Count) : TeamEncryptionBlocker;

    public sealed record TooLarge(IReadOnlyList<TeamItemRef> Items) : TeamEncryptionBlocker;

    // A reason a newer server gives still blocks.
    public sealed record Unknown : TeamEncryptionBlocker;
}

public enum TeamRiskReason
{
    NoKeys,
    NotConfirmed,
    LicenseKey,
    OldApp,

    // A reason a newer server gives still lists the person.
    Unknown,
}

public sealed record TeamOldDevice(string? Name, string? Platform, string? AppVersion, DateTimeOffset? LastSeen);

// Someone who loses the library until they are ready. Devices lists the computers on an old app.
public sealed record TeamPersonAtRisk(
    string Account,
    string? Name,
    string? Email,
    IReadOnlyList<TeamRiskReason> Reasons,
    IReadOnlyList<TeamOldDevice> Devices);

public sealed record TeamEncryptionReadiness(
    TeamEncryptionState State,
    int Unsealed,
    IReadOnlyList<TeamEncryptionBlocker> Blockers,
    IReadOnlyList<TeamPersonAtRisk> People,
    bool SoleHolder);

public enum TeamConversionPhase
{
    Converting,
    Paused,
    WaitingForDecisions,
    WaitingForNetwork,
    Failed,
    Done,
}

public enum TeamUndecidedReason
{
    Changed,
    NotOnThisDevice,
    NoLocalCopy,
}

// An item the owner answers for. Kind is null for one this version doesn't know, which KindName then names. Digest
// names the exact copy shown. Detail is a connection's destination or a query's SQL.
public sealed record TeamUndecidedItem(
    TeamItemKind? Kind,
    string KindName,
    string Id,
    string Digest,
    string? Name,
    string? Detail,
    TeamUndecidedReason Reason);

public sealed record TeamItemDecision(string KindName, string Id, string Digest, bool Keep);

// Code says why a Failed run stopped. Total can grow while a teammate's edit lands.
public sealed record TeamConversion(
    TeamConversionPhase Phase,
    int Done,
    int Total,
    IReadOnlyList<TeamUndecidedItem> Undecided,
    string? Code = null);

// What a team key restart saves and loses: items sent again from this computer, those changed on the server since, and
// those only the server has, which no one can open.
public sealed record TeamRestartPreview(int LocalItems, int NewerOnServer, int OnlyOnServer);

// core/crates/ffi has none of these calls yet. Each one here gets its body, and Mapping.Team reads Encryption and
// Access, once it does.
public sealed partial class TableProSync
{
    private static CoreError NotInCore { get; } = new(
        "sync.not_supported",
        ["sync.not_supported"],
        "the core has no team encryption calls yet",
        null,
        null);

    public Task<TeamEncryptionReadiness> GetTeamEncryptionReadinessAsync(TeamLibraryOwner owner, string teamId) =>
        NotYetAsync<TeamEncryptionReadiness>(owner, teamId);

    // Acknowledged names every person the readiness listed. Throws sync.step_up_required with a challenge.
    public Task<TeamConversion> TurnOnTeamEncryptionAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<string> acknowledged)
    {
        ArgumentNullException.ThrowIfNull(acknowledged);
        return NotYetAsync<TeamConversion>(owner, teamId);
    }

    public Task<TeamConversion> ResumeTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        NotYetAsync<TeamConversion>(owner, teamId);

    public Task PauseTeamConversionAsync(TeamLibraryOwner owner, string teamId) => NotYetAsync<bool>(owner, teamId);

    // Null while this computer runs none.
    public Task<TeamConversion?> GetTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        NotYetAsync<TeamConversion?>(owner, teamId);

    public Task<TeamConversion> DecideTeamItemsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemDecision> decisions)
    {
        ArgumentNullException.ThrowIfNull(decisions);
        return NotYetAsync<TeamConversion>(owner, teamId);
    }

    public Task<IReadOnlyList<TeamItem>> GetTeamItemsToSendAgainAsync(TeamLibraryOwner owner, string teamId) =>
        NotYetAsync<IReadOnlyList<TeamItem>>(owner, teamId);

    public Task<TeamPublish> SendTeamItemsAgainAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items)
    {
        ArgumentNullException.ThrowIfNull(items);
        return NotYetAsync<TeamPublish>(owner, teamId);
    }

    public Task<TeamRestartPreview> GetTeamRestartPreviewAsync(TeamLibraryOwner owner, string teamId) =>
        NotYetAsync<TeamRestartPreview>(owner, teamId);

    public Task RemoveUnreadableTeamItemsAsync(TeamLibraryOwner owner, string teamId) => NotYetAsync<bool>(owner, teamId);

    private Task<T> NotYetAsync<T>(TeamLibraryOwner owner, string teamId)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return Task.FromException<T>(new TableProException(NotInCore));
    }
}
