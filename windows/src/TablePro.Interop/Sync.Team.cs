using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum TeamRole
{
    Owner,
    Admin,
    Editor,
    Member,
}

public enum TeamItemKind
{
    Connection,
    Folder,
    Query,
}

// The id the team stores, byte for byte; the core matches it without case.
public sealed record TeamItemRef(TeamItemKind Kind, string Id);

// FieldsJson is a folder's and a query's JSON object as /v2 keeps them; a connection comes as the core's record instead,
// null for a copy the core refuses to read. UpdatedBy is who last changed it as the server names them to this account,
// null until a pull names anyone.
public sealed record TeamItem(
    TeamItemKind Kind,
    string Id,
    string FieldsJson,
    string? UpdatedBy,
    DateTimeOffset? UpdatedAt,
    TeamConnectionCopy? Connection = null);

// A team's copy of a connection, which this computer never saves: the settings it shows, and the core's record of it
// that a connect, an edit and the check of what it uses here are made from.
public sealed class TeamConnectionCopy
{
    private string? _destination;

    internal TeamConnectionCopy(Native.LibraryConnectionRecord record, string fieldsJson)
    {
        Record = record;
        Connection = Mapping.Connection(Native.CoreMethods.LibraryConnectionForm(record));
        FieldsJson = fieldsJson;
    }

    public SavedConnection Connection { get; }

    // As the team keeps it, with what this computer never takes from a team.
    public string FieldsJson { get; }

    // Where the copy signs in, as the team's secrets are sealed for it: two copies with the same text send a secret to
    // the same place.
    public string Destination => _destination ??= CoreCall.Run(() => Native.CoreMethods.TeamCopyDestination(FieldsJson));

    internal Native.LibraryConnectionRecord Record { get; }
}

// A use of this computer a row from another account would make (core shared_row_local_uses), asked about once per
// destination before its first connect.
public abstract record LocalUse
{
    private LocalUse()
    {
    }

    public sealed record SshAgent(string Host, int Port) : LocalUse;

    public sealed record SshKeyFile(string Host, int Port, string Path) : LocalUse;

    // The keys ssh finds itself, as a copy naming no key file uses them.
    public sealed record SshDefaultKeys(string Host, int Port) : LocalUse;

    public sealed record SshProfile(string Id) : LocalUse;

    // A database file or a server's socket on this computer.
    public sealed record File(string Path) : LocalUse;
}

// A secret of a team connection an edit sets, or clears with a null or empty value; the team keeps every other.
public sealed record TeamSecretChange(SecretKind Kind, string? Value)
{
    // A record's ToString prints every property, and this one holds a password.
    private bool PrintMembers(System.Text.StringBuilder builder)
    {
        builder.Append("Kind = ").Append(Kind).Append(", Value = [REDACTED]");
        return true;
    }
}

// Who Team Library belongs to on this sign-in: the API's origin and the account. Every Team Library call names the
// owner it means, so a call started for one account is refused on the next one's engine.
public sealed record TeamLibraryOwner(string ApiOrigin, string AccountId);

// Role is null until the first scopes answer this run; a team's name comes from the profile. SyncsPasswords is false
// while the team's password sync is off, so a publish carries no password. Until those scopes, so offline too,
// Encryption is null for a team this computer doesn't know as encrypted, and Access for one whose items it lists: null
// never means Ready. UnreadableItems counts, for the owner after a key restart, what no one can open.
// WaitingItems counts, for every role, what this computer holds back until the owner's has encrypted it. A vault is a team
// of its own here: VaultOf names the team it belongs to, null for a team's first vault, and Name is that team's.
public sealed record TeamLibraryTeam(
    string TeamId,
    string? Name,
    TeamRole? Role,
    bool CanWrite,
    IReadOnlyList<TeamItem> Items,
    bool SyncsPasswords = true,
    TeamEncryption? Encryption = null,
    TeamAccess? Access = null,
    int UnreadableItems = 0,
    int WaitingItems = 0,
    string? VaultOf = null,
    string? VaultName = null);

public sealed record TeamFolderEdit(string Id, string Name, string? ParentId, long SortOrder);

public sealed record TeamQueryEdit(
    string Id,
    string Name,
    string Query,
    string? Keyword,
    string? FolderId,
    string? ConnectionId,
    long SortOrder);

// After the pass a publish starts: Edits 0 when the team already held everything as sent. Conflicts wait for Keep mine
// or Keep theirs; Unsent stay on this device, with the pass's error code. SecretsLeftOut says why the connections went
// up without their passwords (sync.team_library.passwords_off, .not_confirmed, .rotation_due, .passwords_role or
// .interactive_sign_in_required). LeftOut are the items of a publish of everything that a move has, which it didn't send.
public sealed record TeamPublish(
    int Edits,
    int Conflicts,
    int Unsent,
    string? Problem,
    string? SecretsLeftOut = null,
    IReadOnlyList<TeamItemRef>? LeftOut = null);

public enum UnsentTeamEditState
{
    Pending,
    Conflict,

    // Refused by the server with Code, until it is discarded or a later publish of the item is taken.
    Refused,

    // An imported edit waiting for the team's first pull.
    Waiting,
}

public sealed record UnsentTeamEdit(
    string TeamId,
    TeamItemRef Item,
    string? Name,
    bool Deletion,
    UnsentTeamEditState State,
    string? Code);

// Past grace or after a lapse a team pulls only and its edits wait.
public sealed record TeamScopeStatus(
    string TeamId,
    DateTimeOffset? LastSynced,
    bool PullOnly,
    bool WriteForbidden,
    string? Problem);

// A synced record by its scope as the wire names it (personal, history or team_...), its kind and its id.
public sealed record SyncRecord(string Scope, string Kind, string RecordId);

// What both sides changed in one team record: values are JSON text, null for a deletion. Digest goes back with the
// choice, so a conflict a pull replaced since is not decided.
public sealed record TeamConflict(
    SyncRecord Record,
    IReadOnlyList<string> Fields,
    string? Mine,
    string? Theirs,
    string Digest);

public enum ConflictChoice
{
    KeepMine,
    KeepTheirs,
}

public enum TeamKeyState
{
    Ok,
    Stopped,
    Ended,
}

public enum MemberKeyStatus
{
    NoKeys,
    AwaitingConfirmation,
    Holder,
    Alert,

    // The person said on this computer that the member's words don't match.
    WordsDiffer,

    // The member's keys are ones only a newer TablePro reads.
    UpdateNeeded,
}

// Holder is whether the member holds the current key, which neither UpdateNeeded nor AwaitingConfirmation says.
public sealed record MemberKeys(
    string Account,
    string? Name,
    string? Email,
    bool IsSelf,
    TeamRole Role,
    MemberKeyStatus Status,
    bool Holder)
{
    public ShownAs ShownAs => new(Name, Email);
}

// A device a team stopped on, which an owner or admin confirms again by rotating when CanReconfirm. ConfirmedAgain when
// this account did already, so once more changes nothing.
public sealed record StoppedDevice(
    string Account,
    string? Name,
    string? Email,
    bool IsSelf,
    string Device,
    long Version,
    bool CanReconfirm,
    bool ConfirmedAgain);

public sealed record TeamKeys(
    string Team,
    string? TeamName,
    long? Version,
    TeamKeyState State,
    StopCause? StoppedCause,
    bool RotationDue,
    bool Holder,
    IReadOnlyList<MemberKeys> Members,
    IReadOnlyList<StoppedDevice> Stopped)
{
    // This account is the team's only owner or admin while another member holds the key (core ADR 0106).
    public bool SoleConfirmer { get; init; }

    // False while this computer has the version but not yet the key objects that say who holds it.
    public bool HoldersKnown { get; init; } = true;

    // False until a pass read the team's roster, as right after the web portal made the team (core ADR 0120).
    public bool RosterKnown { get; init; } = true;

    // A newer key of the team, or of this account, is one only a newer TablePro reads (core ADR 0051, Key suites).
    public bool NeedsUpdate { get; init; }

    public NextVersionWait? NextVersionWaitsFor { get; init; }
}

// The team's next key waits here until this person's new words are compared. They may no longer be in the team, and
// comparing gives them no key, so nothing confirms them after it.
public sealed record NextVersionWait(VaultPerson Person, bool WordsDiffer);

// A secret a member or device that left could read before it left, to change on the server it signs in to (core
// readable_by_removed). Field is core ADR 0056's name for it; the connection's name and engine are this computer's, null
// for a team's copy, which ParentId names.
public sealed record CredentialToRotate(
    string Envelope,
    string ParentKind,
    string ParentId,
    string? ConnectionName,
    string? EngineId,
    string Field);

// A team restart this device holds until the person compares the restarting owner's words (core ADR 0064).
public sealed record HeldRestart(
    string Team,
    long Version,
    string Signer,
    string SignerIdentityKey,
    KeyFingerprint Words,
    bool WordsDiffered);

// Team Library and the team keys (core ADRs 0054 and 0056). A team is its scope name, team_..., the id the profile's
// teams carry; every call reaches TablePro Sync's engine, which runs the team scopes whatever the personal provider.
public sealed partial class TableProSync
{
    // Null while the service holds no engine. Each Team Library call below takes it back and is refused with
    // sync.team_library.other_owner on another account's engine.
    public TeamLibraryOwner? GetTeamLibraryOwner() =>
        _service.TeamLibraryOwner() is { } owner ? new TeamLibraryOwner(owner.ApiOrigin, owner.AccountId) : null;

    // Names come from the profile in the background, so this never waits on the network.
    public async Task<IReadOnlyList<TeamLibraryTeam>> GetTeamLibraryAsync(TeamLibraryOwner owner)
    {
        var expected = Owner(owner);
        return [.. (await CoreCall.RunAsync(() => _service.TeamLibrary(expected)).ConfigureAwait(false)).Select(Mapping.Team)];
    }

    public async Task<IReadOnlyList<TeamScopeStatus>> GetTeamScopeStatusAsync(TeamLibraryOwner owner)
    {
        var expected = Owner(owner);
        return
        [
            .. (await CoreCall.RunAsync(() => _service.TeamScopeStatus(expected)).ConfigureAwait(false))
                .Select(Mapping.TeamStatus),
        ];
    }

    // The saved connections named, as the library holds them; the core builds each one's copy and seals the passwords
    // it signs in with for the team, unless the publish reports why it left them out.
    public async Task<TeamPublish> PublishTeamConnectionsAsync(
        TeamLibraryOwner owner,
        string teamId,
        ConnectionLibrary library,
        IReadOnlyList<Guid> connectionIds)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(library);
        ArgumentNullException.ThrowIfNull(connectionIds);
        var records = await library.RecordsAsync([.. connectionIds]).ConfigureAwait(false);
        return Mapping.Publish(await CoreCall.RunAsync(
            () => _service.PublishTeamConnections(expected, teamId, records)).ConfigureAwait(false));
    }

    // An owner's, admin's or editor's edit of the team's copy, which this computer never saves. Changes names only the
    // secrets the person set or cleared; the team keeps every other (core ADR 0080).
    public async Task<TeamPublish> PublishTeamConnectionEditAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamConnectionCopy copy,
        SavedConnection edited,
        IReadOnlyList<TeamSecretChange> changes)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(copy);
        ArgumentNullException.ThrowIfNull(edited);
        ArgumentNullException.ThrowIfNull(changes);
        var record = Mapping.Edited(copy.Record, edited);
        Native.TeamSecretChangeArg[] args =
        [
            .. changes.Select(change => new Native.TeamSecretChangeArg(
                Mapping.TeamSecretKind(change.Kind),
                string.IsNullOrEmpty(change.Value) ? null : change.Value)),
        ];
        return Mapping.Publish(await CoreCall.RunAsync(
            () => _service.PublishTeamConnectionEdit(expected, teamId, record, args)).ConfigureAwait(false));
    }

    // What the team keeps for its connection, opened only for where the team's copy points now; a kind left out is asked
    // for at the connect.
    public async Task<ConnectionSecrets> GetTeamConnectionSecretsAsync(
        TeamLibraryOwner owner,
        string teamId,
        string connectionId)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentException.ThrowIfNullOrEmpty(connectionId);
        var secrets = await CoreCall.RunAsync(() => _service.TeamConnectionSecrets(expected, teamId, connectionId))
            .ConfigureAwait(false);
        return Mapping.TeamSecrets(secrets);
    }

    // Every saved query and folder this device holds: the core removes what it published before and no longer holds.
    public async Task<TeamPublish> PublishTeamSavedQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamFolderEdit> folders,
        IReadOnlyList<TeamQueryEdit> queries)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(folders);
        ArgumentNullException.ThrowIfNull(queries);
        Native.TeamFolderArg[] folderArgs =
            [.. folders.Select(folder => new Native.TeamFolderArg(folder.Id, folder.Name, folder.ParentId, folder.SortOrder))];
        Native.TeamQueryArg[] queryArgs = [.. queries.Select(Mapping.Query)];
        return Mapping.Publish(await CoreCall.RunAsync(
            () => _service.PublishTeamSavedQueries(expected, teamId, folderArgs, queryArgs)).ConfigureAwait(false));
    }

    public async Task<TeamPublish> RemoveTeamItemsAsync(TeamLibraryOwner owner, string teamId, IReadOnlyList<TeamItemRef> items)
    {
        var expected = Owner(owner);
        ArgumentException.ThrowIfNullOrEmpty(teamId);
        ArgumentNullException.ThrowIfNull(items);
        Native.TeamLibraryItemRef[] refs = [.. items.Select(Mapping.ItemRef)];
        return Mapping.Publish(await CoreCall.RunAsync(() => _service.RemoveTeamItems(expected, teamId, refs))
            .ConfigureAwait(false));
    }

    public async Task<IReadOnlyList<UnsentTeamEdit>> GetUnsentTeamEditsAsync(TeamLibraryOwner owner)
    {
        var expected = Owner(owner);
        return [.. (await CoreCall.RunAsync(() => _service.UnsentTeamEdits(expected)).ConfigureAwait(false)).Select(Mapping.Unsent)];
    }

    // A null team discards every team's, refused and imported edits included.
    public Task DiscardTeamEditsAsync(TeamLibraryOwner owner, string? teamId)
    {
        var expected = Owner(owner);
        return CoreCall.RunAsync(() => _service.DiscardTeamEdits(expected, teamId));
    }

    // After the sign-in ended too, as Sign Out deletes once it has signed out. On failure Team Library stays off for
    // this account until a later delete succeeds.
    public Task DeleteTeamLibraryDataAsync(TeamLibraryOwner owner)
    {
        var expected = Owner(owner);
        return CoreCall.RunAsync(() => _service.DeleteTeamLibraryData(expected));
    }

    public async Task<IReadOnlyList<TeamConflict>> GetConflictsAsync() =>
        [.. (await CoreCall.RunAsync(() => _service.Conflicts()).ConfigureAwait(false)).Select(Mapping.Conflict)];

    // Digest is the conflict's as listed; a pull that replaced it since answers sync.changed.
    public Task ResolveConflictAsync(TeamConflict conflict, ConflictChoice keep)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        var record = Mapping.Record(conflict.Record);
        var choice = keep == ConflictChoice.KeepMine ? Native.ConflictChoiceTag.KeepMine : Native.ConflictChoiceTag.KeepTheirs;
        return CoreCall.RunAsync(() => _service.ResolveConflict(record, conflict.Digest, choice));
    }

    public async Task<TeamKeys> GetTeamKeysAsync(string team)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        return Mapping.Keys(await CoreCall.RunAsync(() => _service.TeamKeys(team)).ConfigureAwait(false));
    }

    public Task CreateTeamKeysAsync(string team)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        return CoreCall.RunAsync(() => _service.CreateTeamKeys(team));
    }

    public Task ConfirmMemberAsync(string team, string account, ShownAs shownAs)
    {
        ArgumentNullException.ThrowIfNull(shownAs);
        ArgumentException.ThrowIfNullOrEmpty(team);
        ArgumentException.ThrowIfNullOrEmpty(account);
        return CoreCall.RunAsync(() => _service.ConfirmMember(team, account, shownAs.ToNative()));
    }

    // Remove names the accounts the new team key leaves out.
    public Task RotateTeamKeyAsync(string team, IReadOnlyList<string> remove)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        ArgumentNullException.ThrowIfNull(remove);
        var accounts = remove.ToArray();
        return CoreCall.RunAsync(() => _service.RotateTeamKey(team, accounts));
    }

    // Confirm names the accounts the restarted team key goes to.
    public Task RestartTeamKeyAsync(string team, IReadOnlyList<string> confirm)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        ArgumentNullException.ThrowIfNull(confirm);
        var accounts = confirm.ToArray();
        return CoreCall.RunAsync(() => _service.RestartTeamKey(team, accounts));
    }

    public async Task<HeldRestart?> GetHeldTeamRestartAsync(string team)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        var held = await CoreCall.RunAsync(() => _service.HeldTeamRestart(team)).ConfigureAwait(false);
        return held is null
            ? null
            : new HeldRestart(
                held.Team,
                held.Version,
                held.Signer,
                held.SignerIk,
                Mapping.Fingerprint(held.Words),
                held.WordsDiffered);
    }

    // SignerIdentityKey is the one GetHeldTeamRestartAsync showed; there is no accept without comparing.
    public Task AcceptTeamRestartAsync(string team, string signerIdentityKey)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        ArgumentException.ThrowIfNullOrEmpty(signerIdentityKey);
        return CoreCall.RunAsync(() => _service.AcceptTeamRestart(team, signerIdentityKey));
    }

    // The team's secrets someone who left could read, for Credentials to rotate.
    public async Task<IReadOnlyList<CredentialToRotate>> GetCredentialsToRotateAsync(string team)
    {
        ArgumentException.ThrowIfNullOrEmpty(team);
        return
        [
            .. (await CoreCall.RunAsync(() => _service.CredentialsToRotate(team)).ConfigureAwait(false))
                .Select(credential => new CredentialToRotate(
                    credential.Envelope,
                    credential.ParentKind,
                    credential.ParentId,
                    credential.ConnectionName,
                    credential.ConnectionDriver,
                    credential.Field)),
        ];
    }

    // This account's words, which a teammate compares when confirming it.
    public async Task<KeyFingerprint> GetOwnFingerprintAsync() =>
        Mapping.Fingerprint(await CoreCall.RunAsync(() => _service.OwnFingerprint()).ConfigureAwait(false));

    public async Task<KeyFingerprint> GetAccountFingerprintAsync(string account, ShownAs? shownAs)
    {
        ArgumentException.ThrowIfNullOrEmpty(account);
        return Mapping.Fingerprint(await CoreCall.RunAsync(() => _service.AccountFingerprint(account, shownAs?.ToNative())).ConfigureAwait(false));
    }

    // identityKey is the one of the words the person saw: the core refuses one it no longer has for the account.
    public Task WordsComparedAsync(string account, string identityKey, ShownAs shownAs)
    {
        ArgumentNullException.ThrowIfNull(shownAs);
        ArgumentException.ThrowIfNullOrEmpty(account);
        ArgumentException.ThrowIfNullOrEmpty(identityKey);
        return CoreCall.RunAsync(() => _service.WordsCompared(account, identityKey, shownAs.ToNative()));
    }

    // Nothing is shared with that key until a later comparison matches or the account's keys change.
    public Task AccountWordsDifferAsync(string account, string identityKey)
    {
        ArgumentException.ThrowIfNullOrEmpty(account);
        ArgumentException.ThrowIfNullOrEmpty(identityKey);
        return CoreCall.RunAsync(() => _service.AccountWordsDiffer(account, identityKey));
    }

    private static Native.TeamLibraryOwnerArg Owner(TeamLibraryOwner owner)
    {
        ArgumentNullException.ThrowIfNull(owner);
        return new Native.TeamLibraryOwnerArg(owner.ApiOrigin, owner.AccountId);
    }
}
