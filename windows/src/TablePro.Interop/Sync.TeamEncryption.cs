using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// How far a team's library is encrypted (core ADR 0152). It only moves forward.
public enum TeamEncryptionState
{
    // The server can't encrypt, or its administrator keeps turning it on closed.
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

// Why this computer has nothing to show or send for a team; always Ready for one that isn't encrypted.
public enum TeamAccess
{
    Ready,
    WaitingForConfirmation,
    NoTeamKey,

    // The account never set up its own keys.
    NoAccountKeys,
    SignInNeeded,
    ApprovalNeeded,

    // The items show and edits wait.
    RotationDue,
    RestartHeld,

    // The items show and edits wait: this computer couldn't check the team's current key. TeamKeys.StoppedCause says why.
    KeyStopped,

    // Edits wait: the team's next key is there, and it hangs on someone whose words this person has to compare first. The
    // items show where this computer opens the current key.
    CompareWords,

    // The items show and edits never leave this computer, which takes no new key of the team.
    KeyEnded,

    // The items this computer opens show and edits wait, until an update reads the team's newer key.
    UpdateNeeded,

    // As RotationDue, but the rotation waits for people whose newest keys this version can't read. TeamKeys names them.
    RotationBlocked,
}

// Name is null for an item whose name can't be read.
public sealed record TeamNamedItem(TeamItemRef Item, string? Name);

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

    public sealed record TooLarge(IReadOnlyList<TeamNamedItem> Items) : TeamEncryptionBlocker;

    // A reason a newer server gives still blocks.
    public sealed record Unknown(string Code) : TeamEncryptionBlocker;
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

public sealed record TeamOldDevice(
    string Device,
    string? Name,
    string? Platform,
    string? AppVersion,
    DateTimeOffset? LastSeen);

// Someone who loses the library until they are ready. Devices lists the computers on an old app.
public sealed record TeamPersonAtRisk(
    string Account,
    string? Name,
    string? Email,
    bool IsSelf,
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

    // Paused here, after a relaunch, or started on another computer.
    Paused,
    WaitingForDecisions,
    WaitingForNetwork,
    Failed,
    Done,
}

public enum TeamUndecidedReason
{
    // It differs from this computer's copy, or sets something this computer doesn't keep from a team.
    Changed,
    NotOnThisDevice,
    NoLocalCopy,

    // It looks encrypted and doesn't open.
    Unreadable,

    // The server refused it once encrypted. Keep does nothing for it, and Resume sends it again.
    Refused,

    // A connection, or a change to one, the owner hasn't approved on this computer yet. Keeping it doesn't approve it here.
    WaitingForApproval,

    // The same, once the owner chose not to apply it on this computer.
    NotApplied,

    // The server's copy signs in elsewhere than the one on this computer.
    NewDestination,

    // Its id differs from another item's only in case, so only removing it settles it.
    SameId,
}

// Where a connection goes and what it runs. Port is text, since the server's copy may hold anything.
public sealed record TeamConnectionShown(
    string? Engine = null,
    string? Host = null,
    string? Port = null,
    string? Database = null,
    string? Username = null,
    string? SshHost = null,
    string? TunnelCommand = null,
    string? StartupCommands = null);

// Path names the member as the item nests it, as sshConfig.port. Value is null for one named like a secret.
public sealed record TeamMemberShown(string Path, string? Value);

// An item the owner answers for, with all its copy on the server sets. Kind is null for one this version doesn't know,
// which KindName then names. Digest names the exact copy shown, and Code is the server's own word for why a Refused one was.
// DestinationChanged holds under any reason, and is false for a connection this computer doesn't have.
public sealed record TeamUndecidedItem(
    TeamItemKind? Kind,
    string KindName,
    string Id,
    string Digest,
    string? Name,
    TeamConnectionShown? Connection,
    string? Query,
    IReadOnlyList<TeamMemberShown> Others,
    TeamUndecidedReason Reason,
    string? Code = null,
    bool DestinationChanged = false);

public sealed record TeamItemDecision(string KindName, string Id, string Digest, bool Keep);

// Code says why a Failed run stopped. Total is 0 until the server first said, and can grow while a teammate's edit lands.
public sealed record TeamConversion(
    TeamConversionPhase Phase,
    int Done,
    int Total,
    IReadOnlyList<TeamUndecidedItem> Undecided,
    string? Code = null);

// What a team key restart saves and loses: items sent again from this computer, those changed on the server since, and
// those only the server has, which no one can open.
public sealed record TeamRestartPreview(int LocalItems, int NewerOnServer, int OnlyOnServer);

// The core encrypts a team's library in the background; SyncChanges.Status says when any of this changed. Turning it on
// and the conversion are the owner's alone, else sync.team_library.not_owner.
public sealed partial class TableProSync
{
    // Syncs first, then asks the server, so it can take a few seconds.
    public async Task<TeamEncryptionReadiness> GetTeamEncryptionReadinessAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return Mapping.Readiness(await CoreCall.RunAsync(() => _service.TeamEncryptionReadiness(expected, teamId))
            .ConfigureAwait(false));
    }

    // Acknowledged names every person the readiness listed. Throws sync.step_up_required with a challenge, and
    // sync.team_library.not_ready for a new blocker or person.
    public async Task<TeamConversion> TurnOnTeamEncryptionAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<string> acknowledged)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(acknowledged);
        var accounts = acknowledged.ToArray();
        return Mapping.Conversion(await CoreCall.RunAsync(
            () => _service.TurnOnTeamEncryption(expected, teamId, accounts)).ConfigureAwait(false));
    }

    public async Task<TeamConversion> ResumeTeamConversionAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return Mapping.Conversion(await CoreCall.RunAsync(() => _service.ResumeTeamConversion(expected, teamId))
            .ConfigureAwait(false));
    }

    public Task PauseTeamConversionAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return CoreCall.RunAsync(() => _service.PauseTeamConversion(expected, teamId));
    }

    // Null unless the team is being encrypted or this run finished encrypting it, and until the first pass said so.
    // Never waits on the network.
    public async Task<TeamConversion?> GetTeamConversionAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return await CoreCall.RunAsync(() => _service.TeamConversion(expected, teamId)).ConfigureAwait(false) is { } running
            ? Mapping.Conversion(running)
            : null;
    }

    // An item the server changed since comes back in Undecided with another digest.
    public async Task<TeamConversion> DecideTeamItemsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemDecision> decisions)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(decisions);
        Native.TeamItemDecisionArg[] args =
        [
            .. decisions.Select(each => new Native.TeamItemDecisionArg(each.KindName, each.Id, each.Digest, each.Keep)),
        ];
        return Mapping.Conversion(await CoreCall.RunAsync(() => _service.DecideTeamItems(expected, teamId, args))
            .ConfigureAwait(false));
    }

    // After a restore, for an owner or admin: what this computer holds and the server lost or serves older. Reads the
    // server.
    public async Task<IReadOnlyList<TeamNamedItem>> GetTeamItemsToSendAgainAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return
        [
            .. (await CoreCall.RunAsync(() => _service.TeamItemsToSendAgain(expected, teamId)).ConfigureAwait(false))
                .Select(Mapping.NamedItem),
        ];
    }

    public async Task<TeamPublish> SendTeamItemsAgainAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(items);
        Native.TeamLibraryItemRef[] refs = [.. items.Select(Mapping.ItemRef)];
        return Mapping.Publish(await CoreCall.RunAsync(() => _service.SendTeamItemsAgain(expected, teamId, refs))
            .ConfigureAwait(false));
    }

    public async Task<TeamRestartPreview> GetTeamRestartPreviewAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return Mapping.RestartPreview(await CoreCall.RunAsync(() => _service.TeamRestartPreview(expected, teamId))
            .ConfigureAwait(false));
    }

    // The items TeamLibraryTeam.UnreadableItems counts, deleted for the whole team. Answers how many went.
    public async Task<int> RemoveUnreadableTeamItemsAsync(TeamLibraryOwner owner, string teamId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        return checked((int)await CoreCall.RunAsync(() => _service.RemoveUnreadableTeamItems(expected, teamId))
            .ConfigureAwait(false));
    }
}
