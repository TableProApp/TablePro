using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Team Library's and the team keys' records; times cross as milliseconds from the Unix epoch.
internal static partial class Mapping
{
    public static TeamLibraryTeam Team(Native.TeamLibraryTeamInfo team) => new(
        team.TeamId,
        team.Name,
        team.Role is { } role ? Role(role) : null,
        team.CanWrite,
        [.. team.Items.Select(Item)],
        team.SyncsPasswords,
        team.Encryption is { } encryption ? Encryption(encryption) : null,
        team.Access is { } access ? Access(access) : null,
        checked((int)team.UnreadableItems),
        checked((int)team.WaitingItems),
        team.VaultOf,
        team.VaultName);

    public static TeamItem Item(Native.TeamLibraryItemInfo item) => new(
        Kind(item.Kind),
        item.Id,
        item.FieldsJson,
        item.UpdatedBy,
        item.UpdatedAtMs is { } at ? DateTimeOffset.FromUnixTimeMilliseconds(at) : null,
        item.Connection is { } connection ? new TeamConnectionCopy(connection, item.FieldsJson) : null);

    public static TeamCopyServer Server(Native.TeamCopyServerInfo server) => new(
        server.Host,
        server.Port,
        Tls(server.TlsMode),
        server.Username,
        server.DnsSeedList,
        server.RefusedSignIn);

    public static TeamScopeStatus TeamStatus(Native.TeamScopeStatusInfo status) => new(
        status.TeamId,
        status.LastSyncedMs is { } at ? DateTimeOffset.FromUnixTimeMilliseconds(at) : null,
        status.PullOnly,
        status.WriteForbidden,
        status.Problem);

    public static TeamPublish Publish(Native.TeamPublishInfo publish) => new(
        checked((int)publish.Edits),
        checked((int)publish.Conflicts),
        checked((int)publish.Unsent),
        publish.Problem,
        publish.SecretsLeftOut,
        [.. publish.LeftOut.Select(Ref)]);

    // Core ADR 0056's names for a team connection's secrets; a kind this app has no field for stays with the team.
    public static string TeamSecretKind(SecretKind kind) => kind switch
    {
        SecretKind.SshPassword => "ssh_password",
        SecretKind.SshPassphrase => "ssh_key_passphrase",
        _ => "password",
    };

    public static ConnectionSecrets TeamSecrets(IEnumerable<Native.TeamSecretArg> secrets)
    {
        var opened = ConnectionSecrets.None;
        foreach (var secret in secrets)
        {
            opened = secret.Kind switch
            {
                "password" => opened with { DatabasePassword = secret.Value },
                "ssh_password" => opened with { SshPassword = secret.Value },
                "ssh_key_passphrase" => opened with { SshPassphrase = secret.Value },
                _ => opened,
            };
        }

        return opened;
    }

    // The form's fields over the team's copy, which keeps its id and what the form does not show: its icon, its order,
    // the tunnel's options and a tunnel switched off; the connect timeout goes in the details, which a team write takes.
    public static Native.LibraryConnectionRecord Edited(Native.LibraryConnectionRecord copy, SavedConnection edited)
    {
        var record = Record(edited);
        var ssh = record.Ssh is { } typed
            ? typed with { Options = copy.Connection.Ssh?.Options }
            : copy.Connection.Ssh is { Enabled: false } off ? off : null;
        var kept = copy with
        {
            Connection = record with
            {
                Id = copy.Connection.Id,
                AuthMode = copy.Connection.AuthMode,
                Icon = copy.Connection.Icon,
                Order = copy.Connection.Order,
                Ssh = ssh,
            },
            Details = Native.CoreMethods.ConnectionDetailsWithConnectTimeout(copy.Details, record.ConnectTimeoutSecs),
        };
        // The copy holds SQL Server's sign-in in its details too.
        return CoreCall.Run(() => Native.CoreMethods.LibraryConnectionWithAuthMode(kept, record.AuthMode));
    }

    public static LocalUse LocalUse(Native.LocalUseInfo use) => use switch
    {
        Native.LocalUseInfo.SshAgent agent => new LocalUse.SshAgent(agent.Host, agent.Port),
        Native.LocalUseInfo.SshKeyFile key => new LocalUse.SshKeyFile(key.Host, key.Port, key.Path),
        Native.LocalUseInfo.SshDefaultKeys keys => new LocalUse.SshDefaultKeys(keys.Host, keys.Port),
        Native.LocalUseInfo.SshProfile profile => new LocalUse.SshProfile(profile.Id),
        Native.LocalUseInfo.File file => new LocalUse.File(file.Path),
        _ => throw new ArgumentOutOfRangeException(nameof(use)),
    };

    public static Native.TeamLibraryItemRef ItemRef(TeamItemRef item) => new(
        item.Kind switch
        {
            TeamItemKind.Connection => Native.TeamLibraryKindTag.Connection,
            TeamItemKind.Folder => Native.TeamLibraryKindTag.Folder,
            _ => Native.TeamLibraryKindTag.Query,
        },
        item.Id);

    public static UnsentTeamEdit Unsent(Native.UnsentTeamEditInfo edit) => new(
        edit.TeamId,
        Ref(edit.Item),
        edit.Name,
        edit.Deletion,
        edit.State switch
        {
            Native.UnsentTeamEditTag.Conflict => UnsentTeamEditState.Conflict,
            Native.UnsentTeamEditTag.Refused => UnsentTeamEditState.Refused,
            Native.UnsentTeamEditTag.Waiting => UnsentTeamEditState.Waiting,
            _ => UnsentTeamEditState.Pending,
        },
        (edit.State as Native.UnsentTeamEditTag.Refused)?.Code);

    public static TeamConflict Conflict(Native.TeamConflictInfo conflict) => new(
        new SyncRecord(conflict.Record.Scope, conflict.Record.Kind, conflict.Record.RecordId),
        [.. conflict.Fields],
        conflict.Mine,
        conflict.Theirs,
        conflict.Digest);

    public static Native.SyncRecordRef Record(SyncRecord record) => new(record.Scope, record.Kind, record.RecordId);

    public static TeamKeys Keys(Native.TeamKeysInfo keys) => new(
        keys.Team,
        keys.TeamName,
        keys.Version,
        keys.State switch
        {
            Native.KeyVersionStateTag.Stopped => TeamKeyState.Stopped,
            Native.KeyVersionStateTag.Ended => TeamKeyState.Ended,
            _ => TeamKeyState.Ok,
        },
        keys.StoppedCause is { } cause ? Stop(cause) : null,
        keys.RotationDue,
        keys.Holder,
        [.. keys.Members.Select(member => new MemberKeys(
            member.Account,
            member.Name,
            member.Email,
            member.IsSelf,
            Role(member.Role),
            member.Status switch
            {
                Native.MemberKeyStatusTag.AwaitingConfirmation => MemberKeyStatus.AwaitingConfirmation,
                Native.MemberKeyStatusTag.Holder => MemberKeyStatus.Holder,
                Native.MemberKeyStatusTag.Alert => MemberKeyStatus.Alert,
                Native.MemberKeyStatusTag.WordsDiffer => MemberKeyStatus.WordsDiffer,
                Native.MemberKeyStatusTag.UpdateNeeded => MemberKeyStatus.UpdateNeeded,
                _ => MemberKeyStatus.NoKeys,
            },
            member.Holder))],
        [.. keys.Stopped.Select(stopped => new StoppedDevice(
            stopped.Account,
            stopped.Name,
            stopped.Email,
            stopped.IsSelf,
            stopped.Device,
            stopped.Version,
            stopped.CanReconfirm,
            stopped.ConfirmedAgain))])
    {
        SoleConfirmer = keys.SoleConfirmer,
        HoldersKnown = keys.HoldersKnown,
        RosterKnown = keys.RosterKnown,
        NeedsUpdate = keys.NeedsUpdate,
        NextVersionWaitsFor = keys.NextVersionWaitsFor is { } waits ? new NextVersionWait(Person(waits.Person), waits.WordsDiffer) : null,
    };

    private static TeamItemKind Kind(Native.TeamLibraryKindTag kind) => kind switch
    {
        Native.TeamLibraryKindTag.Connection => TeamItemKind.Connection,
        Native.TeamLibraryKindTag.Folder => TeamItemKind.Folder,
        _ => TeamItemKind.Query,
    };

    private static TeamRole Role(Native.TeamRoleTag role) => role switch
    {
        Native.TeamRoleTag.Owner => TeamRole.Owner,
        Native.TeamRoleTag.Admin => TeamRole.Admin,
        Native.TeamRoleTag.Editor => TeamRole.Editor,
        _ => TeamRole.Member,
    };
}
