using System.Globalization;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum ApprovalRecordKind
{
    TeamConnection,
    Other,
}

// The name a value's row takes, as the connection form names the row that sets it.
public enum ApprovalLabel
{
    Type,
    Host,
    Port,
    Database,
    File,
    UserName,
    SignIn,
    Authentication,
    EntraSignIn,
    DatabaseUrl,
    CredentialProfile,
    PasswordSource,
    DatabaseIndex,
    ConnectionOptions,
    DnsSeedList,
    AuthenticationDatabase,
    OracleConnectionType,
    OracleServiceName,
    OracleSid,
    OracleRole,
    OracleNetworkEncryption,
    ReplicaSet,
    MoreHosts,
    ChannelBinding,
    SshProfile,
    SshRoute,
    SshTunnel,
    SshHost,
    SshPort,
    SshUserName,
    SshAuthentication,
    PrivateKey,
    AgentSocket,
    JumpHosts,
    RemoteFileAccess,
    RemoteFile,
    TunnelCommand,
    TunnelMethod,
    KubernetesResource,
    KubernetesNamespace,
    KubernetesContext,
    SsmTargetKind,
    SsmTarget,
    SsmTagKey,
    SsmTagValue,
    AwsProfile,
    AwsRegion,
    Encryption,
    CaCertificate,
    ClientCertificate,
    ClientKey,
    CertificateHostName,
    Tls,
    SafeMode,
    StartupCommands,
    ExternalClients,
    AiAssistant,
    AiRules,
    AiToolsAlwaysAllowed,
}

// A value in the words the connection form shows it in.
public enum ApprovalWord
{
    On,
    Off,
    None,
    NotSet,
    Empty,
    Localhost,
    ProfileFromAnotherDevice,
    SafeModeOff,
    SafeModeConfirmWrites,
    SafeModeReadOnly,
    AiAsk,
    AiAllow,
    AiNever,
    ExternalBlocked,
    ExternalReadOnly,
    ExternalReadWrite,
    SshAgent,
    SshPrivateKey,
    SshPassword,
    SshKeyboardInteractive,
    TlsDisable,
    TlsNotEncrypted,
    TlsPrefer,
    TlsRequire,
    TlsVerifyCa,
    TlsVerifyFull,
    AuthPassword,
    AuthWindows,
    AuthEntraId,
    EntraAccessToken,
    EntraBrowser,
    OracleServiceName,
    OracleSid,
    OracleRoleNormal,
    OracleRoleSysDba,
    OracleRoleSysOper,
    OracleEncryptionAccepted,
    OracleEncryptionRequested,
    OracleEncryptionRequired,
    OracleEncryptionRejected,
    TunnelKubectl,
    TunnelAwsSsm,
    TunnelCustomNotFromTeam,
    SsmTargetInstance,
    SsmTargetTag,
}

public abstract record ApprovalValue
{
    private ApprovalValue()
    {
    }

    public sealed record Text(string Value) : ApprovalValue;

    // Several texts the page joins as a list.
    public sealed record Texts(IReadOnlyList<string> Values) : ApprovalValue;

    // Code or JSON, shown whole in a fixed-width font.
    public sealed record Code(string Value) : ApprovalValue;

    public sealed record Word(ApprovalWord Value) : ApprovalValue;

    // A tunnel method this build's core never reads from a team, as sent.
    public sealed record NotFromTeam(string Value) : ApprovalValue;

    // A value with no word in a field that has them, as sent: the core takes it for another one than its text says.
    public sealed record NotRecognized(string Value) : ApprovalValue;

    // A sign-in no driver here has, by the code of the error a connect ends with.
    public sealed record Refused(string ErrorCode) : ApprovalValue;

    // A list of objects, one line per object with every member it holds, since the core approves the list whole.
    public sealed record Lines(IReadOnlyList<IReadOnlyList<ApprovalMember>> Items) : ApprovalValue;
}

// Why nothing here uses a value, which approving still keeps in the record.
public enum ApprovalUnused
{
    // A team's copy has no place for it, such as a file on the device that wrote it.
    FromTeam,

    // The record's database makes no use of it.
    ByEngine,

    // A tunnel of another method or target reads it.
    ByTunnel,

    // The servers are looked up by the host's name.
    BySeedList,

    // Only the drivers of TablePro for macOS read it.
    OnlyByMac,
}

// Label null names the member by Key, as the record holds it.
public sealed record ApprovalMember(ApprovalLabel? Label, string Key, ApprovalValue Value)
{
    public ApprovalUnused? Unused { get; init; }
}

// From is null for a record new to this PC, which has no value of its own. Label null names the row by Key.
public sealed record ApprovalRow(string Id, ApprovalLabel? Label, string Key, ApprovalValue? From, ApprovalValue To)
{
    // Set when another row of the record reads alike, so each also names its member.
    public string? Member { get; init; }

    // From and To read alike though what waits differs, such as in a URL's password, which the page never shows.
    public bool ChangedOutOfSight { get; init; }

    // What the record's own member says where a driver field decides what To is.
    public ApprovalValue? Instead { get; init; }

    // The pulled value shows without a part the page never shows.
    public bool LeavesOut { get; init; }

    public ApprovalUnused? Unused { get; init; }
}

// Title is null for a record with no name. Rows is empty only for a record that names nothing it waits for.
public sealed record ApprovalItem(
    RecordApproval Record,
    string? Title,
    ApprovalRecordKind Kind,
    bool IsNew,
    IReadOnlyList<ApprovalRow> Rows);

// The changes of one vault. Vault is null while no team has a second one, and for a vault this account was taken out of.
public sealed record ApprovalGroup(TeamVaultRow? Vault, IReadOnlyList<ApprovalItem> Items);

// Engine takes a record's type: a linked engine's display name (tablepro-records, DRIVER_TYPES) or this PC's engine id.
// NamesDestination takes a driver field's id and says whether it names where the connection goes, as the core's field
// trust does. TeamReads takes a field and its JSON value and says whether a connection made from a team's copy uses it.
public sealed record ApprovalLookup(
    Func<string, DatabaseEngine?> Engine,
    Func<string, bool> NamesDestination,
    Func<string, string, bool> TeamReads)
{
    // What a connect from a team's copy opens, by the copy's JSON; null for one the core can't read.
    public Func<string, TeamCopyServer?> Server { get; init; } = _ => null;

    // This PC's copy of a team's connection as JSON, null when it has none.
    public Func<SyncRecord, string?> Held { get; init; } = _ => null;

    public static ApprovalLookup None { get; } = new(_ => null, _ => false, (_, _) => true);
}

// Only Team Library changes wait (core ADR 0114), and every value that waits shows: approving applies it, used here or
// not, and the core may open a connection with a value the form has no row for.
public static class SyncApprovalItems
{
    private const int NameLimit = 80;

    private const string TlsModeMember = "/sslConfig/mode";
    private const string SshEnabledMember = "/sshConfig/enabled";
    private const string TunnelMethodMember = "/tunnelCommand/method";
    private const string TargetKindMember = "/tunnelCommand/awsTargetKind";

    private const string HostMember = "/host";
    private const string PortMember = "/port";
    private const string UserMember = "/username";
    private const string SignInMember = "/signIn";
    private const string SafeModeMember = "/safeModeLevel";

    // Every member of a connection, so one a newer build adds to a team's copy still reads in the form's place.
    private static readonly string[] Order =
    [
        "type", "host", "port", "database", "username", "sign_in", "auth_mode", "credential_profile_id",
        "credential_reference", "redis_database", "network_options", "additional_fields", "ssh_profile_id", "ssh_config", "ssh_route",
        "tunnel_command", "ssl_config", "safe_mode_level", "startup_commands", "external_access", "ai_policy",
        "ai_rules", "ai_always_allowed_tools",
    ];

    // A tunnel preset's members as the macOS form lays them out, since the core lists them by name.
    private static readonly string[] TunnelOrder =
    [
        "method", "kubernetes_resource", "kubernetes_namespace", "kubernetes_context", "aws_target_kind", "aws_target",
        "aws_tag_key", "aws_tag_value", "aws_profile", "aws_region",
    ];

    public static IReadOnlyList<ApprovalItem> Items(IReadOnlyList<RecordApproval> records, ApprovalLookup lookup)
    {
        ArgumentNullException.ThrowIfNull(records);
        ArgumentNullException.ThrowIfNull(lookup);
        return [.. records.Select(record => Item(record, lookup))];
    }

    // Two copies of one team item, told apart in the review's own rows; From null shows what To sets, as for a new record.
    // EveryField adds what To sets without changing it, as a row without From: all but what no
    // approval is ever asked about.
    public static IReadOnlyList<ApprovalRow> Compare(
        string kind,
        string? from,
        string to,
        ApprovalLookup lookup,
        bool everyField = false)
    {
        ArgumentNullException.ThrowIfNull(kind);
        ArgumentNullException.ThrowIfNull(to);
        ArgumentNullException.ThrowIfNull(lookup);
        var fields = new List<FieldApproval>();
        Walk(Members(from), Members(to), string.Empty, fields);
        if (from is not null && !everyField
            && fields.All(field => Unchanged(field.Current, field.Pulled)))
        {
            return [];
        }

        var record = new RecordApproval(
            new SyncRecord(string.Empty, kind, string.Empty), null, from is null, string.Empty, fields);
        return Item(record, lookup, compared: true, everyField).Rows;
    }

    // As the core walks a record: into an object either copy holds, and any other value whole.
    private static void Walk(JsonElement? left, JsonElement? right, string prefix, List<FieldApproval> fields)
    {
        var names = new[] { left, right }.OfType<JsonElement>()
            .SelectMany(side => side.EnumerateObject().Select(member => member.Name))
            .Distinct(StringComparer.Ordinal)
            .Order(StringComparer.Ordinal);
        foreach (var name in names)
        {
            var (a, b) = (MemberOf(left, name), MemberOf(right, name));
            var pointer = prefix + "/" + name.Replace("~", "~0", StringComparison.Ordinal).Replace("/", "~1", StringComparison.Ordinal);
            if ((a ?? b) is not null && (a is null || IsObject(a)) && (b is null || IsObject(b)))
            {
                Walk(a, b, pointer, fields);
            }
            else
            {
                fields.Add(new FieldApproval(pointer, a?.GetRawText(), b?.GetRawText(), string.Empty));
            }
        }
    }

    private static JsonElement? Members(string? json) => Parse(json) is { ValueKind: JsonValueKind.Object } members ? members : null;

    private static bool IsObject(JsonElement? value) => value is { ValueKind: JsonValueKind.Object };

    private static JsonElement? MemberOf(JsonElement? side, string name) =>
        side is { } members && members.TryGetProperty(name, out var value) ? Held(value) : null;

    // In the order the lists show the vaults, and each vault's items as they came.
    public static IReadOnlyList<ApprovalGroup> Groups(IReadOnlyList<ApprovalItem> items, IReadOnlyList<TeamVaultRow> vaults)
    {
        ArgumentNullException.ThrowIfNull(items);
        ArgumentNullException.ThrowIfNull(vaults);
        var known = vaults.Select(vault => vault.Id).ToHashSet(StringComparer.Ordinal);
        return
        [
            .. vaults
                .Select(vault => new ApprovalGroup(vault, [.. items.Where(item => item.Record.Record.Scope == vault.Id)]))
                .Append(new ApprovalGroup(null, [.. items.Where(item => !known.Contains(item.Record.Record.Scope))]))
                .Where(group => group.Items.Count > 0),
        ];
    }

    public static ApprovalRecordKind KindOf(string kind) => kind == "library_connection"
        ? ApprovalRecordKind.TeamConnection
        : ApprovalRecordKind.Other;

    private static List<string> PartsOf(string field) =>
        [.. field.Split('/').Skip(1).Select(part => part.Replace("~1", "/", StringComparison.Ordinal)
            .Replace("~0", "~", StringComparison.Ordinal))];

    // A JSON Pointer (RFC 6901) in snake case: Team Library keeps camel case, and a driver field's id stays as typed.
    public static IReadOnlyList<string> PathOf(string field, string kind)
    {
        ArgumentNullException.ThrowIfNull(field);
        ArgumentNullException.ThrowIfNull(kind);
        var parts = PartsOf(field);
        if (!kind.StartsWith("library_", StringComparison.Ordinal))
        {
            return parts;
        }

        for (var index = 0; index < parts.Count; index++)
        {
            if (index > 0 && parts[index - 1] is "additional_fields" or "options")
            {
                break;
            }

            parts[index] = SnakeCase(parts[index]);
        }

        return parts;
    }

    // A character nobody sees shows as its code point, so a value never reads as another. A name decides nothing, so
    // keepEmoji leaves the ones that make up an emoji there.
    public static string Visible(string text, bool keepLineBreaks = false, bool keepEmoji = false)
    {
        ArgumentNullException.ThrowIfNull(text);
        var shown = new StringBuilder(text.Length);
        var runes = text.EnumerateRunes().ToList();
        for (var index = 0; index < runes.Count; index++)
        {
            var rune = runes[index];
            var keeps = (keepLineBreaks && rune.Value is '\n' or '\r' or '\t') || (keepEmoji && JoinsEmoji(runes, index));
            if (!keeps && IsHidden(rune))
            {
                shown.Append(CultureInfo.InvariantCulture, $"<U+{rune.Value:X4}>");
            }
            else
            {
                shown.Append(rune.ToString());
            }
        }

        return shown.ToString();
    }

    private static bool EverWaits(IReadOnlyList<string> path) =>
        path[0] is not ("name" or "color" or "icon_name" or "connect_timeout_seconds" or "query_timeout_seconds");

    // One variation selector after a picture, or one joiner between two.
    private static bool JoinsEmoji(List<Rune> runes, int index) => runes[index].Value switch
    {
        0xFE0F => index > 0 && IsPicture(runes[index - 1]),
        0x200D => index > 0 && index + 1 < runes.Count && IsPicture(runes[index + 1])
            && (IsPicture(runes[index - 1]) || (runes[index - 1].Value == 0xFE0F && JoinsEmoji(runes, index - 1))),
        _ => false,
    };

    private static bool IsPicture(Rune rune) => rune.Value is (>= 0x2600 and <= 0x27BF) or (>= 0x1F300 and <= 0x1FAFF);

    // Compared: the fields are two whole copies, so one that is missing is in neither.
    private static ApprovalItem Item(
        RecordApproval record, ApprovalLookup lookup, bool compared = false, bool everyField = false)
    {
        var kind = record.Record.Kind;
        var recordKind = KindOf(kind);
        var isConnection = recordKind == ApprovalRecordKind.TeamConnection;
        // A change says only what waits. With this PC's copy beside it the rest is known too, the engine first.
        var whole = record;
        var isWhole = record.NewRecord || compared;
        if (isConnection && !isWhole && lookup.Held(record.Record) is { } held && Members(held) is { } copy)
        {
            var changes = new List<FieldApproval>();
            Walk(copy, Members(CopyOf(record.Fields, held).ToJsonString()), string.Empty, changes);
            (whole, isWhole) = (record with { Fields = changes }, true);
        }

        var type = isConnection ? Pulled(whole, "/type") : null;
        var engine = type is null ? null : lookup.Engine(type);
        bool Matters(FieldApproval field) => record.NewRecord
            ? SetsSomething(field.Pulled)
            : !Unchanged(field.Current, field.Pulled)
                || (everyField && EverWaits(PathOf(field.Field, kind)) && SetsSomething(field.Pulled));

        ApprovalRow Row(FieldApproval field)
        {
            var path = PathOf(field.Field, kind);
            var (label, key) = LabelOf(path, engine);
            var fileEngine = engine is { DefaultPort: null };
            var from = record.NewRecord || (everyField && Unchanged(field.Current, field.Pulled))
                ? null
                : ValueOf(field.Current, path, fileEngine, lookup);
            var to = ValueOf(field.Pulled, path, fileEngine, lookup);
            return new ApprovalRow(field.Field, label, key, from, to)
            {
                ChangedOutOfSight = from is not null && Same(from, to),
                LeavesOut = LeavesOut(field.Pulled, path, Naming(path, fileEngine, lookup)),
                Unused = isConnection ? Unused(whole, field, path, to, engine, lookup, isWhole) : null,
            };
        }

        var named = record.Fields.Where(field => PathOf(field.Field, kind).Count > 0).ToList();
        // Nobody decides a record that shows nothing, so one that sets or changes nothing shows all it sent.
        var fields = named.Where(Matters).ToList() is { Count: > 0 } matter ? matter : named;
        var rows = fields.Select(Row).ToList();
        if (isConnection && isWhole)
        {
            SayWhatItOpens(rows, whole, lookup, everyField);
        }

        return new ApprovalItem(record, Title(record.Name), recordKind, record.NewRecord, Distinct(Ordered(rows, kind), kind));
    }

    private static bool IsIn(string field, string member) =>
        field == member || field.StartsWith(member + "/", StringComparison.Ordinal);

    // What the core makes of a whole copy where it isn't what the copy's own members say. A new record and EveryField say
    // all of it, and a comparison only what changes.
    private static void SayWhatItOpens(
        List<ApprovalRow> rows, RecordApproval record, ApprovalLookup lookup, bool everyField)
    {
        var before = record.NewRecord
            ? null
            : record with { Fields = [.. record.Fields.Select(field => field with { Pulled = field.Current })] };
        var saysAll = record.NewRecord || everyField;
        bool Shows(string field) => rows.Exists(row => row.Id == field);

        if (everyField || Shows(SafeModeMember))
        {
            Settle(
                rows,
                SafeModeMember,
                ApprovalLabel.SafeMode,
                before is null ? null : PulledValue(before, SafeModeMember, lookup),
                PulledValue(record, SafeModeMember, lookup));
        }

        // Settings of a tunnel that never opens read as one without these.
        if (saysAll && !OpensSsh(record)
            && (rows.Exists(row => IsIn(row.Id, "/sshConfig")) || (everyField && !OpensPreset(record))))
        {
            var was = before is null ? null : Word(OpensSsh(before) ? ApprovalWord.On : ApprovalWord.Off);
            Settle(rows, SshEnabledMember, ApprovalLabel.SshTunnel, was, Word(ApprovalWord.Off));
        }

        if (saysAll && rows.Exists(row => IsIn(row.Id, "/tunnelCommand")) && !OpensPreset(record))
        {
            SayNoPreset(rows);
        }

        if (ServerOf(record, lookup) is { } server)
        {
            SayTheServer(rows, (record, server), before, lookup, saysAll);
        }
    }

    // Host, port, user name and encryption as a connect uses them. A driver field can decide each of them, and the
    // copy's own member says another one then.
    private static void SayTheServer(
        List<ApprovalRow> rows,
        (RecordApproval Record, TeamCopyServer Server) after,
        RecordApproval? before,
        ApprovalLookup lookup,
        bool saysAll)
    {
        var old = before is not null && ServerOf(before, lookup) is { } held ? (before, held) : default;
        (string, ApprovalLabel, Func<RecordApproval, TeamCopyServer, ApprovalLookup, ApprovalValue?>)[] members =
        [
            (HostMember, ApprovalLabel.Host, HostOf),
            (PortMember, ApprovalLabel.Port, PortOf),
            (UserMember, ApprovalLabel.UserName, UserOf),
            (TlsModeMember, ApprovalLabel.Encryption, ModeOf),
        ];
        foreach (var (field, label, opened) in members)
        {
            if (opened(after.Record, after.Server, lookup) is not { } to)
            {
                continue;
            }

            var from = old.before is null ? null : opened(old.before, old.held, lookup);
            var own = PulledValue(after.Record, field, lookup);
            var shows = rows.Exists(row => row.Id == field);
            var differs = to != own || (from is not null && from != PulledValue(old.before!, field, lookup));
            // Off is said even where nothing differs: a copy that says it and one without a mode both mean it.
            var isMode = field == TlsModeMember;
            var saysOff = isMode && saysAll && to == Word(ApprovalWord.TlsDisable);
            if (saysOff || (shows && isMode) || ((saysAll || shows) && differs) || (from is not null && from != to))
            {
                // Each engine opens Preferred in a mode of its own, and no other setting has a part in that.
                var overrules = to != own && Sets(after.Record, field) && own is not ApprovalValue.NotRecognized
                    && own != Word(ApprovalWord.TlsPrefer);
                Settle(rows, field, label, from, to, overrules ? own : null);
            }
        }

        // The names come from a lookup of the host, and each brings its port.
        if (after.Server.DnsSeedList && rows.FindIndex(row => row.Id == PortMember) is >= 0 and var port)
        {
            rows[port] = rows[port] with { Unused = ApprovalUnused.BySeedList };
        }

        var refused = after.Server.RefusedSignIn;
        if (refused is not null && (saysAll || refused != old.held?.RefusedSignIn))
        {
            Settle(rows, SignInMember, ApprovalLabel.SignIn, null, new ApprovalValue.Refused(refused));
        }
    }

    // One row for the member, with no old value when it reads like the new one.
    private static void Settle(
        List<ApprovalRow> rows,
        string field,
        ApprovalLabel label,
        ApprovalValue? from,
        ApprovalValue to,
        ApprovalValue? instead = null)
    {
        var at = rows.FindIndex(row => row.Id == field);
        var row = (at < 0 ? new ApprovalRow(field, label, field, null, to) : rows[at]) with
        {
            From = from == to ? null : from,
            To = to,
            ChangedOutOfSight = false,
            Instead = instead,
        };
        if (at >= 0 && rows[at].To == to)
        {
            rows[at] = row;
            return;
        }

        rows.RemoveAll(each => each.Id == field);
        var group = field[..field.LastIndexOf('/')];
        var first = rows.FindIndex(each => IsIn(each.Id, group));
        rows.Insert(first < 0 ? rows.Count : first, row);
    }

    private static TeamCopyServer? ServerOf(RecordApproval record, ApprovalLookup lookup) =>
        lookup.Server(CopyOf(record.Fields, "{}").ToJsonString());

    // A copy as it is once the fields hold what was pulled.
    private static JsonObject CopyOf(IReadOnlyList<FieldApproval> fields, string held)
    {
        var copy = Parse(held) is { ValueKind: JsonValueKind.Object } members ? JsonObject.Create(members)! : [];
        foreach (var field in fields)
        {
            Put(copy, PartsOf(field.Field), Held(Parse(field.Pulled)) is null ? null : JsonNode.Parse(field.Pulled!));
        }

        return copy;
    }

    private static void Put(JsonObject copy, List<string> path, JsonNode? value)
    {
        var at = copy;
        foreach (var part in path.SkipLast(1))
        {
            if (at[part] is not JsonObject inner)
            {
                if (value is null)
                {
                    return;
                }

                at[part] = inner = [];
            }

            at = inner;
        }

        if (value is not null && path.Count > 0)
        {
            at[path[^1]] = value;
        }
        else if (path.Count > 0)
        {
            at.Remove(path[^1]);
        }
    }

    private static bool OpensHosts(RecordApproval record, ApprovalLookup lookup) =>
        Pulled(record, "/type") is { } type && lookup.Engine(type) is { DefaultPort: not null };

    // A file has no host, and the core reads a team's blank one as localhost.
    private static ApprovalValue HostOf(RecordApproval record, TeamCopyServer server, ApprovalLookup lookup)
    {
        var own = Pulled(record, HostMember)?.Trim();
        return !OpensHosts(record, lookup) || own == server.Host ? PulledValue(record, HostMember, lookup)
            : string.IsNullOrEmpty(own) && server.Host == "localhost" ? Word(ApprovalWord.Localhost)
            : new ApprovalValue.Text(Visible(DestinationText.ShownHost(server.Host)));
    }

    private static ApprovalValue PortOf(RecordApproval record, TeamCopyServer server, ApprovalLookup lookup)
    {
        var own = PulledValue(record, PortMember, lookup);
        var port = Pulled(record, "/type") is { } type ? lookup.Engine(type)?.DefaultPort : null;
        return !OpensHosts(record, lookup) || server.DnsSeedList || server.Port == 0
            || (server.Port == port && !Sets(record, PortMember))
            ? own
            : new ApprovalValue.Text(server.Port.ToString(CultureInfo.InvariantCulture));
    }

    private static ApprovalValue UserOf(RecordApproval record, TeamCopyServer server, ApprovalLookup lookup) =>
        !OpensHosts(record, lookup) || (Pulled(record, UserMember) ?? string.Empty).Trim() == server.UserName.Trim()
            ? PulledValue(record, UserMember, lookup)
            : server.UserName.Length == 0 ? Word(ApprovalWord.NotSet)
            : new ApprovalValue.Text(Visible(server.UserName));

    // Null where there is none to say: an engine that can't take the mode refuses to connect.
    private static ApprovalValue? ModeOf(RecordApproval record, TeamCopyServer server, ApprovalLookup lookup)
    {
        // The core checks in full where it doesn't know the mode, and the row says which one that is.
        if (server.Tls == TlsMode.VerifyFull && Pulled(record, TlsModeMember) is not null
            && PulledValue(record, TlsModeMember, lookup) is ApprovalValue.NotRecognized unknown)
        {
            return unknown;
        }

        var engine = Pulled(record, "/type") is { } type ? lookup.Engine(type) : null;
        ApprovalWord? mode = server.Tls switch
        {
            // Preferred reads as encrypted where the server can, and some engines then open without.
            TlsMode.Disable => PulledValue(record, TlsModeMember, lookup) == Word(ApprovalWord.TlsPrefer)
                ? ApprovalWord.TlsNotEncrypted
                : ApprovalWord.TlsDisable,
            TlsMode.Prefer => ApprovalWord.TlsPrefer,
            TlsMode.Require => ApprovalWord.TlsRequire,
            TlsMode.VerifyCa => ApprovalWord.TlsVerifyCa,
            TlsMode.VerifyFull => ApprovalWord.TlsVerifyFull,
            _ => null,
        };
        return mode is { } word && (engine is null || engine.SupportedTlsModes.Contains(server.Tls))
            ? Word(word)
            : null;
    }

    private static bool Sets(RecordApproval record, string field) =>
        SetsSomething(record.Fields.FirstOrDefault(sent => sent.Field == field)?.Pulled);

    private static ApprovalValue PulledValue(RecordApproval record, string field, ApprovalLookup lookup) => ValueOf(
        record.Fields.FirstOrDefault(sent => sent.Field == field)?.Pulled,
        PathOf(field, record.Record.Kind),
        fileEngine: false,
        lookup);

    // A method with words of its own against a team already says it isn't used.
    private static void SayNoPreset(List<ApprovalRow> rows)
    {
        var method = rows.FindIndex(row => row.Id == TunnelMethodMember);
        if (method < 0)
        {
            Settle(rows, TunnelMethodMember, ApprovalLabel.TunnelMethod, null, Word(ApprovalWord.None));
        }
        else if (rows[method].To is ApprovalValue.Word { Value: ApprovalWord.TunnelAwsSsm })
        {
            rows[method] = rows[method] with { Unused = ApprovalUnused.FromTeam };
        }
    }

    // Only a true turns the tunnel on, so settings without one are of a tunnel that never opens.
    private static bool OpensSsh(RecordApproval record) =>
        record.Fields.Any(field => field.Field == SshEnabledMember && Parse(field.Pulled) is { ValueKind: JsonValueKind.True });

    // A target of no kind is an instance, and one of a kind this build doesn't know opens nothing.
    private static bool OpensPreset(RecordApproval record) => TunnelOf(Pulled(record, TunnelMethodMember) ?? string.Empty) switch
    {
        Tunnel.Kubectl => true,
        Tunnel.AwsSsm => PulledTargetKind(record) is not null,
        _ => false,
    };

    private static TargetKind? PulledTargetKind(RecordApproval record) =>
        record.Fields.Any(field => field.Field == TargetKindMember && Held(Parse(field.Pulled)) is not null)
            ? TargetKindOf(Pulled(record, TargetKindMember))
            : TargetKind.Instance;

    // A changed record names its method and target kind only when they change, and another value says nothing then.
    private static bool TunnelIgnores(RecordApproval record, string member, bool isWhole)
    {
        bool Knows(string field) => isWhole || record.Fields.Any(sent => sent.Field == field);
        var tunnel = TunnelOf(Pulled(record, TunnelMethodMember) ?? string.Empty);
        if (Knows(TunnelMethodMember) && tunnel is not (Tunnel.Kubectl or Tunnel.AwsSsm))
        {
            return false;
        }

        var target = Knows(TargetKindMember) ? PulledTargetKind(record) : null;
        return member switch
        {
            "/tunnelCommand/awsTarget" => tunnel == Tunnel.Kubectl || target == TargetKind.Tag,
            "/tunnelCommand/awsTagKey" or "/tunnelCommand/awsTagValue" =>
                tunnel == Tunnel.Kubectl || target == TargetKind.Instance,
            TargetKindMember or "/tunnelCommand/awsProfile" or "/tunnelCommand/awsRegion" => tunnel == Tunnel.Kubectl,
            "/tunnelCommand/kubernetesResource" or "/tunnelCommand/kubernetesNamespace"
                or "/tunnelCommand/kubernetesContext" => tunnel == Tunnel.AwsSsm,
            _ => false,
        };
    }

    // A value with words against it needs no second note.
    private static ApprovalUnused? Unused(
        RecordApproval record,
        FieldApproval field,
        IReadOnlyList<string> path,
        ApprovalValue to,
        DatabaseEngine? engine,
        ApprovalLookup lookup,
        bool isWhole)
    {
        if (to is ApprovalValue.NotFromTeam or ApprovalValue.NotRecognized || field.Field == SshEnabledMember)
        {
            return null;
        }

        var value = SetsSomething(field.Pulled) ? field.Pulled : field.Current;
        if (value is not null && SetsSomething(value) && !lookup.TeamReads(field.Field, value))
        {
            return ApprovalUnused.FromTeam;
        }

        if (path is ["additional_fields", var id] && id.EndsWith("SkipTLSVerify", StringComparison.Ordinal))
        {
            return ApprovalUnused.OnlyByMac;
        }

        if (SetsSomething(field.Pulled) && TunnelIgnores(record, field.Field, isWhole))
        {
            return ApprovalUnused.ByTunnel;
        }

        return path[0] == "ssl_config" && engine is { SupportedTlsModes.Count: 0 } ? ApprovalUnused.ByEngine : null;
    }

    private static string? Pulled(RecordApproval record, string pointer) =>
        Parse(record.Fields.FirstOrDefault(field => field.Field == pointer)?.Pulled) is { ValueKind: JsonValueKind.String } text
            ? text.GetString()
            : null;

    // A name as a title or a sentence takes it, null without one.
    public static string? Title(string? name) =>
        name?.Trim() is { Length: > 0 } trimmed ? Cut(Visible(trimmed, keepEmoji: true)) : null;

    private static string Cut(string shown) => shown.Length > NameLimit ? shown[..NameLimit] + "..." : shown;

    private enum Tunnel
    {
        Kubectl,
        AwsSsm,
        Custom,
        Other,
    }

    private enum TargetKind
    {
        Instance,
        Tag,
    }

    private static (ApprovalLabel? Label, string Key) LabelOf(IReadOnlyList<string> path, DatabaseEngine? engine) =>
        (ConnectionLabel(path, engine), Visible(path is ["additional_fields", var id] ? id : string.Join('.', path)));

    private static ApprovalLabel? ConnectionLabel(IReadOnlyList<string> path, DatabaseEngine? engine)
    {
        var sub = path.Count > 1 ? path[1] : null;
        return path[0] switch
        {
            "type" => ApprovalLabel.Type,
            "host" => ApprovalLabel.Host,
            "port" => ApprovalLabel.Port,
            // A file engine keeps its path there, which its form calls File.
            "database" => engine is { DefaultPort: null } ? ApprovalLabel.File : ApprovalLabel.Database,
            "username" => ApprovalLabel.UserName,
            "auth_mode" => ApprovalLabel.Authentication,
            "additional_fields" when sub == "mssqlAuthMethod" => ApprovalLabel.Authentication,
            "additional_fields" when sub == "entraSignIn" => ApprovalLabel.EntraSignIn,
            "additional_fields" when sub == "databaseUrl" => ApprovalLabel.DatabaseUrl,
            "additional_fields" when sub == "duckdbFilePath" => ApprovalLabel.File,
            "additional_fields" when sub == "oracleConnectionType" => ApprovalLabel.OracleConnectionType,
            "additional_fields" when sub == "oracleServiceName" => ApprovalLabel.OracleServiceName,
            "additional_fields" when sub == "oracleSID" => ApprovalLabel.OracleSid,
            "additional_fields" when sub == "oracleRole" => ApprovalLabel.OracleRole,
            "additional_fields" when sub == "oracleNetworkEncryption" => ApprovalLabel.OracleNetworkEncryption,
            "safe_mode_level" => ApprovalLabel.SafeMode,
            "ai_policy" => ApprovalLabel.AiAssistant,
            "ai_rules" => ApprovalLabel.AiRules,
            "ai_always_allowed_tools" => ApprovalLabel.AiToolsAlwaysAllowed,
            "startup_commands" => ApprovalLabel.StartupCommands,
            "redis_database" => ApprovalLabel.DatabaseIndex,
            "ssh_profile_id" => ApprovalLabel.SshProfile,
            "credential_profile_id" => ApprovalLabel.CredentialProfile,
            "external_access" => ApprovalLabel.ExternalClients,
            "ssh_route" => ApprovalLabel.SshRoute,
            "credential_reference" => ApprovalLabel.PasswordSource,
            "ssh_config" => sub switch
            {
                "host" => ApprovalLabel.SshHost,
                "port" => ApprovalLabel.SshPort,
                "username" => ApprovalLabel.SshUserName,
                "auth_method" => ApprovalLabel.SshAuthentication,
                "private_key_path" => ApprovalLabel.PrivateKey,
                "agent_socket_path" => ApprovalLabel.AgentSocket,
                "jump_hosts" => ApprovalLabel.JumpHosts,
                "remote_file_access" => ApprovalLabel.RemoteFileAccess,
                "remote_file_path" => ApprovalLabel.RemoteFile,
                _ => ApprovalLabel.SshTunnel,
            },
            "tunnel_command" => sub switch
            {
                "method" => ApprovalLabel.TunnelMethod,
                "kubernetes_resource" => ApprovalLabel.KubernetesResource,
                "kubernetes_namespace" => ApprovalLabel.KubernetesNamespace,
                "kubernetes_context" => ApprovalLabel.KubernetesContext,
                "aws_target_kind" => ApprovalLabel.SsmTargetKind,
                "aws_target" => ApprovalLabel.SsmTarget,
                "aws_tag_key" => ApprovalLabel.SsmTagKey,
                "aws_tag_value" => ApprovalLabel.SsmTagValue,
                "aws_profile" => ApprovalLabel.AwsProfile,
                "aws_region" => ApprovalLabel.AwsRegion,
                _ => ApprovalLabel.TunnelCommand,
            },
            "ssl_config" => sub switch
            {
                "mode" => ApprovalLabel.Encryption,
                "ca_certificate_path" => ApprovalLabel.CaCertificate,
                "client_certificate_path" => ApprovalLabel.ClientCertificate,
                "client_key_path" => ApprovalLabel.ClientKey,
                "server_name" => ApprovalLabel.CertificateHostName,
                _ => ApprovalLabel.Tls,
            },
            "network_options" => sub switch
            {
                "dns_seed_list" => ApprovalLabel.DnsSeedList,
                "auth_database" => ApprovalLabel.AuthenticationDatabase,
                "replica_set" => ApprovalLabel.ReplicaSet,
                "more_hosts" => ApprovalLabel.MoreHosts,
                "channel_binding" => ApprovalLabel.ChannelBinding,
                _ => ApprovalLabel.ConnectionOptions,
            },
            _ => null,
        };
    }

    // Destination first, then how it signs in, then what runs and what AI may do, as the connection form orders them.
    private static List<ApprovalRow> Ordered(List<ApprovalRow> rows, string kind)
    {
        int Rank(ApprovalRow row) => PathOf(row.Id, kind) is [var head, ..] && Array.IndexOf(Order, head) is >= 0 and var at
            ? at
            : Order.Length;
        int Place(ApprovalRow row) => PathOf(row.Id, kind) is ["tunnel_command", var member]
            && Array.IndexOf(TunnelOrder, member) is >= 0 and var at
            ? at
            : TunnelOrder.Length;
        return
        [
            .. rows.Select((row, index) => (row, index)).OrderBy(pair => Rank(pair.row)).ThenBy(pair => Place(pair.row))
                .ThenBy(pair => pair.index).Select(pair => pair.row),
        ];
    }

    // Two rows of a record never read alike: a name that repeats also names each row's member.
    private static IReadOnlyList<ApprovalRow> Distinct(List<ApprovalRow> rows, string kind)
    {
        static string Shown(ApprovalRow row) => row.Label is { } label ? "label:" + label : "key:" + row.Key;
        var counts = rows.GroupBy(Shown, StringComparer.Ordinal).ToDictionary(group => group.Key, group => group.Count());
        return
        [
            .. rows.Select(row => counts[Shown(row)] > 1
                ? row with { Member = Visible(PathOf(row.Id, kind) is [.., var last] ? last : row.Id) }
                : row),
        ];
    }

    // Nothing to show for a new record: no value, or an empty one.
    private static bool SetsSomething(string? json) => Parse(json) switch
    {
        null => false,
        { ValueKind: JsonValueKind.Null } => false,
        { ValueKind: JsonValueKind.String } text => text.GetString() is { Length: > 0 },
        { ValueKind: JsonValueKind.Array } list => list.GetArrayLength() > 0,
        { ValueKind: JsonValueKind.Object } members => members.EnumerateObject().Any(),
        _ => true,
    };

    // How a value that may name a server shows, and null for any other.
    private static Func<string, string>? Naming(IReadOnlyList<string> path, bool fileEngine, ApprovalLookup lookup) =>
        path is ["additional_fields", var id]
            ? text => DestinationText.ShownField(id, text, lookup.NamesDestination)
            : string.Join('/', path) switch
            {
                "host" or "ssh_config/host" or "network_options/more_hosts" => DestinationText.ShownHost,
                // A file engine keeps its path there, which may name a file with a # or @ in it.
                "database" => fileEngine ? DestinationText.ShownFile : DestinationText.ShownDatabase,
                _ => null,
            };

    private static bool LeavesOut(string? json, IReadOnlyList<string> path, Func<string, string>? naming)
    {
        var parsed = Parse(json);
        if (path is ["additional_fields", _])
        {
            return EntryValue(parsed) is { } entry && Cuts(naming, entry);
        }

        return parsed switch
        {
            { ValueKind: JsonValueKind.String } text => Cuts(naming, text.GetString()),
            { ValueKind: JsonValueKind.Array } list => list.EnumerateArray().Any(item => item.ValueKind switch
            {
                JsonValueKind.String => Cuts(naming, item.GetString()),
                JsonValueKind.Object => item.TryGetProperty("host", out var host) && host.ValueKind == JsonValueKind.String
                    && Cuts(DestinationText.ShownHost, host.GetString()),
                _ => false,
            }),
            _ => false,
        };
    }

    private static bool Cuts(Func<string, string>? naming, string? text) =>
        naming is not null && text is not null && DestinationText.LeavesOut(text, naming(text));

    private static ApprovalValue ValueOf(string? json, IReadOnlyList<string> path, bool fileEngine, ApprovalLookup lookup)
    {
        var parsed = Parse(json);
        var naming = Naming(path, fileEngine, lookup);
        if (path is ["additional_fields", _])
        {
            return EntryValue(parsed) switch
            {
                { Length: > 0 } entry when parsed is { ValueKind: JsonValueKind.String } && DriverWord(path[1], entry) is { } word =>
                    Word(word),
                { Length: > 0 } entry when path[1] is "mssqlAuthMethod" or "entraSignIn" or "oracleConnectionType"
                    or "oracleRole" or "oracleNetworkEncryption" => new ApprovalValue.NotRecognized(Visible(entry)),
                { Length: > 0 } entry => new ApprovalValue.Text(Visible(naming?.Invoke(entry) ?? entry)),
                { } => Word(ApprovalWord.Empty),
                null => Word(ApprovalWord.NotSet),
            };
        }

        var key = string.Join('/', path);
        return parsed switch
        {
            // A team's copy leaves SSL/TLS out while it is off, and the core reads none as off.
            null or { ValueKind: JsonValueKind.Null } when key == "ssl_config/mode" => Word(ApprovalWord.TlsDisable),
            null or { ValueKind: JsonValueKind.Null } when key == "safe_mode_level" => Word(ApprovalWord.SafeModeOff),
            // Anything but true leaves the tunnel off.
            not { ValueKind: JsonValueKind.True } when key == "ssh_config/enabled" => Word(ApprovalWord.Off),
            null or { ValueKind: JsonValueKind.Null } => Word(ApprovalWord.NotSet),
            { } other when other.ValueKind != JsonValueKind.String && HasWords(key) =>
                new ApprovalValue.NotRecognized(Visible(Sorted(other))),
            { ValueKind: JsonValueKind.True } => Word(ApprovalWord.On),
            { ValueKind: JsonValueKind.False } => Word(ApprovalWord.Off),
            { ValueKind: JsonValueKind.Number } number => new ApprovalValue.Text(number.GetRawText()),
            // Empty is not none, and a record may hold either.
            { ValueKind: JsonValueKind.String } text => text.GetString() is { Length: > 0 } given
                ? TextValue(given, key, naming)
                : Word(ApprovalWord.Empty),
            { ValueKind: JsonValueKind.Array } list => ListValue(list, key, naming, lookup),
            { } other => new ApprovalValue.Code(Visible(Sorted(other))),
        };
    }

    private static ApprovalWord? DriverWord(string field, string value) => (field, value) switch
    {
        ("mssqlAuthMethod", "sql") => ApprovalWord.AuthPassword,
        ("mssqlAuthMethod", "windows") => ApprovalWord.AuthWindows,
        ("mssqlAuthMethod", "entra") => ApprovalWord.AuthEntraId,
        ("entraSignIn", "token") => ApprovalWord.EntraAccessToken,
        ("entraSignIn", "browser") => ApprovalWord.EntraBrowser,
        ("oracleConnectionType", "service") => ApprovalWord.OracleServiceName,
        ("oracleConnectionType", "sid") => ApprovalWord.OracleSid,
        ("oracleRole", "normal") => ApprovalWord.OracleRoleNormal,
        ("oracleRole", "sysdba") => ApprovalWord.OracleRoleSysDba,
        ("oracleRole", "sysoper") => ApprovalWord.OracleRoleSysOper,
        ("oracleNetworkEncryption", "accepted") => ApprovalWord.OracleEncryptionAccepted,
        ("oracleNetworkEncryption", "requested") => ApprovalWord.OracleEncryptionRequested,
        ("oracleNetworkEncryption", "required") => ApprovalWord.OracleEncryptionRequired,
        ("oracleNetworkEncryption", "rejected") => ApprovalWord.OracleEncryptionRejected,
        _ => null,
    };

    private static ApprovalValue TextValue(string text, string key, Func<string, string>? naming)
    {
        ApprovalWord? word = key switch
        {
            "startup_commands" or "ai_rules" or "query" => null,
            "safe_mode_level" => SafeModeWord(text),
            "ai_policy" => text switch
            {
                "never" => ApprovalWord.AiNever,
                "askEachTime" => ApprovalWord.AiAsk,
                "alwaysAllow" => ApprovalWord.AiAllow,
                _ => null,
            },
            "external_access" => text switch
            {
                "blocked" => ApprovalWord.ExternalBlocked,
                "readOnly" => ApprovalWord.ExternalReadOnly,
                "readWrite" => ApprovalWord.ExternalReadWrite,
                _ => null,
            },
            "ssh_config/auth_method" => SshWord(text),
            "ssl_config/mode" => TlsWord(text),
            "auth_mode" => text switch
            {
                "password" => ApprovalWord.AuthPassword,
                "kerberos" => ApprovalWord.AuthWindows,
                _ => null,
            },
            "tunnel_command/method" => TunnelOf(text) switch
            {
                Tunnel.Kubectl => ApprovalWord.TunnelKubectl,
                Tunnel.AwsSsm => ApprovalWord.TunnelAwsSsm,
                // The core reads a team's custom command as no tunnel, since it would run whatever a teammate typed.
                Tunnel.Custom => ApprovalWord.TunnelCustomNotFromTeam,
                _ => null,
            },
            "tunnel_command/aws_target_kind" => TargetKindOf(text) switch
            {
                TargetKind.Instance => ApprovalWord.SsmTargetInstance,
                TargetKind.Tag => ApprovalWord.SsmTargetTag,
                _ => null,
            },
            _ => null,
        };
        if (word is { } known)
        {
            return Word(known);
        }

        return key switch
        {
            "startup_commands" or "ai_rules" or "query" => new ApprovalValue.Code(Visible(text, keepLineBreaks: true)),
            "tunnel_command/method" => new ApprovalValue.NotFromTeam(Visible(text)),
            // A team syncs no profiles, so the profile is another device's.
            "ssh_profile_id" or "credential_profile_id" => Word(ApprovalWord.ProfileFromAnotherDevice),
            _ when HasWords(key) => new ApprovalValue.NotRecognized(Visible(text)),
            _ => new ApprovalValue.Text(Visible(naming?.Invoke(text) ?? text)),
        };
    }

    private static bool HasWords(string key) =>
        key is "safe_mode_level" or "ai_policy" or "external_access" or "ssh_config/auth_method" or "ssl_config/mode" or "auth_mode"
            or "tunnel_command/method" or "tunnel_command/aws_target_kind";

    // The level a session here runs, as the connection form shows a stricter macOS level (core SafeModeLevel::enforced).
    private static ApprovalWord? SafeModeWord(string level) => level switch
    {
        "silent" or "off" => ApprovalWord.SafeModeOff,
        "alert" or "confirmWrites" => ApprovalWord.SafeModeConfirmWrites,
        "alertFull" or "safeMode" or "safeModeFull" or "readOnly" => ApprovalWord.SafeModeReadOnly,
        _ => null,
    };

    // The spellings the core reads; it takes any other for a password.
    private static ApprovalWord? SshWord(string method) => method switch
    {
        "SSH Agent" or "sshAgent" or "agent" => ApprovalWord.SshAgent,
        "Private Key" or "privateKey" or "publicKey" => ApprovalWord.SshPrivateKey,
        "Password" or "password" => ApprovalWord.SshPassword,
        "Keyboard Interactive" or "keyboardInteractive" => ApprovalWord.SshKeyboardInteractive,
        "None" or "none" => ApprovalWord.None,
        _ => null,
    };

    // A jump host signs in with a key or the agent, and the core takes any other method for the agent.
    private static ApprovalWord? HopWord(string method) =>
        SshWord(method) is { } word and (ApprovalWord.SshAgent or ApprovalWord.SshPrivateKey) ? word : null;

    private static string Escaped(string name) =>
        name.Replace("~", "~0", StringComparison.Ordinal).Replace("/", "~1", StringComparison.Ordinal);

    // Case, spaces, - and _ aside, as the core reads a team copy's mode; it takes any other for full verification.
    private static ApprovalWord? TlsWord(string mode)
    {
        var letters = mode.Where(character => !char.IsWhiteSpace(character) && character is not ('_' or '-'));
        return string.Concat(letters.Select(char.ToLowerInvariant)) switch
        {
            "disabled" or "disable" => ApprovalWord.TlsDisable,
            "preferred" or "prefer" => ApprovalWord.TlsPrefer,
            "required" or "require" => ApprovalWord.TlsRequire,
            "verifyca" => ApprovalWord.TlsVerifyCa,
            "verifyidentity" or "verifyfull" => ApprovalWord.TlsVerifyFull,
            _ => null,
        };
    }

    // Exact spellings, as the core's team reader matches them: a near miss opens no tunnel, so it never reads as one.
    private static Tunnel TunnelOf(string wire) => wire switch
    {
        "kubectl" => Tunnel.Kubectl,
        "awsSSM" => Tunnel.AwsSsm,
        "custom" => Tunnel.Custom,
        _ => Tunnel.Other,
    };

    private static TargetKind? TargetKindOf(string? wire) => wire switch
    {
        "instance" => TargetKind.Instance,
        "tag" => TargetKind.Tag,
        _ => null,
    };

    private static ApprovalValue ListValue(JsonElement list, string key, Func<string, string>? naming, ApprovalLookup lookup)
    {
        var items = list.EnumerateArray().ToList();
        if (items.Count == 0)
        {
            return Word(ApprovalWord.None);
        }

        if (items.All(item => item.ValueKind == JsonValueKind.String))
        {
            var texts = items.Select(item => item.GetString() ?? string.Empty);
            return new ApprovalValue.Texts([
                .. texts.Select(text => Visible(naming?.Invoke(text) ?? text)),
            ]);
        }

        if (items.All(item => item.ValueKind == JsonValueKind.Object))
        {
            return new ApprovalValue.Lines([.. items.Select(item => Members(item, key, lookup))]);
        }

        return new ApprovalValue.Code(Visible(Sorted(list)));
    }

    // Every member but the item's own id, known ones first, so a change to any of them shows.
    private static List<ApprovalMember> Members(JsonElement item, string key, ApprovalLookup lookup)
    {
        var isHop = key == "ssh_config/jump_hosts";
        ApprovalUnused? Unused(string name, JsonElement value) =>
            isHop && SetsSomething(value.GetRawText())
                && !lookup.TeamReads("/sshConfig/jumpHosts/0/" + Escaped(name), value.GetRawText())
                ? ApprovalUnused.FromTeam
                : null;
        (string Key, ApprovalLabel Label)[] known = isHop
            ?
            [
                ("username", ApprovalLabel.UserName),
                ("host", ApprovalLabel.Host),
                ("port", ApprovalLabel.Port),
                ("authMethod", ApprovalLabel.Authentication),
                ("privateKeyPath", ApprovalLabel.PrivateKey),
            ]
            : [];
        var members = new List<ApprovalMember>();
        foreach (var (name, label) in known)
        {
            if (item.TryGetProperty(name, out var value))
            {
                members.Add(new ApprovalMember(label, name, Member(value, name)) { Unused = Unused(name, value) });
            }
        }

        foreach (var property in item.EnumerateObject()
                     .Where(property => property.Name != "id" && !known.Any(entry => entry.Key == property.Name))
                     .OrderBy(property => property.Name, StringComparer.Ordinal))
        {
            members.Add(new ApprovalMember(null, Visible(property.Name), Member(property.Value, property.Name))
            {
                Unused = Unused(property.Name, property.Value),
            });
        }

        return members;
    }

    private static ApprovalValue Member(JsonElement value, string key) => value.ValueKind switch
    {
        JsonValueKind.Null => Word(ApprovalWord.NotSet),
        JsonValueKind.True => Word(ApprovalWord.On),
        JsonValueKind.False => Word(ApprovalWord.Off),
        JsonValueKind.Number => new ApprovalValue.Text(value.GetRawText()),
        JsonValueKind.String when key == "authMethod" && value.GetString() is { Length: > 0 } method =>
            HopWord(method) is { } word ? Word(word) : new ApprovalValue.NotRecognized(Visible(method)),
        JsonValueKind.String when key == "host" && value.GetString() is { Length: > 0 } host =>
            new ApprovalValue.Text(Visible(DestinationText.ShownHost(host))),
        JsonValueKind.String => value.GetString() is { Length: > 0 } text
            ? new ApprovalValue.Text(Visible(text))
            : Word(ApprovalWord.Empty),
        _ => new ApprovalValue.Text(Visible(Sorted(value))),
    };

    private static ApprovalValue.Word Word(ApprovalWord word) => new(word);

    // By what the page shows: a list compares by its items, which record equality does not.
    private static bool Same(ApprovalValue left, ApprovalValue right) => (left, right) switch
    {
        (ApprovalValue.Texts a, ApprovalValue.Texts b) => a.Values.SequenceEqual(b.Values, StringComparer.Ordinal),
        (ApprovalValue.Lines a, ApprovalValue.Lines b) => a.Items.Count == b.Items.Count
            && a.Items.Zip(b.Items).All(pair => pair.First.Count == pair.Second.Count
                && pair.First.Zip(pair.Second).All(members => members.First.Label == members.Second.Label
                    && members.First.Key == members.Second.Key
                    && Same(members.First.Value, members.Second.Value))),
        _ => left == right,
    };

    // The same JSON, member order aside, never the same words: two profiles read alike, and an empty host is not none.
    private static bool Unchanged(string? current, string? pulled)
    {
        if (string.Equals(current, pulled, StringComparison.Ordinal))
        {
            return true;
        }

        var (a, b) = (Parse(current), Parse(pulled));
        if ((current is not null && a is null) || (pulled is not null && b is null))
        {
            return false;
        }

        // A null member is one the record does not hold, as a merge patch reads it.
        return (Held(a), Held(b)) switch
        {
            ({ } left, { } right) => string.Equals(Sorted(left), Sorted(right), StringComparison.Ordinal),
            (null, null) => true,
            _ => false,
        };
    }

    private static JsonElement? Held(JsonElement? value) => value is { ValueKind: JsonValueKind.Null } ? null : value;

    // A team's driver field is a text, and one of another shape, which nothing here uses, shows as its JSON.
    private static string? EntryValue(JsonElement? value) => Held(value) switch
    {
        null => null,
        { ValueKind: JsonValueKind.String } text => text.GetString(),
        { } other => Sorted(other),
    };

    private static JsonElement? Parse(string? json)
    {
        if (json is null)
        {
            return null;
        }

        try
        {
            using var document = JsonDocument.Parse(json);
            return document.RootElement.Clone();
        }
        catch (JsonException)
        {
            return null;
        }
    }

    // Members in key order, as the core compares them, and slashes as typed.
    private static string Sorted(JsonElement value)
    {
        using var buffer = new MemoryStream();
        using (var writer = new Utf8JsonWriter(buffer, new JsonWriterOptions { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping }))
        {
            Write(writer, value);
        }

        return Encoding.UTF8.GetString(buffer.ToArray());
    }

    private static void Write(Utf8JsonWriter writer, JsonElement value)
    {
        switch (value.ValueKind)
        {
            case JsonValueKind.Object:
                writer.WriteStartObject();
                foreach (var property in value.EnumerateObject().OrderBy(property => property.Name, StringComparer.Ordinal))
                {
                    writer.WritePropertyName(property.Name);
                    Write(writer, property.Value);
                }

                writer.WriteEndObject();
                break;
            case JsonValueKind.Array:
                writer.WriteStartArray();
                foreach (var item in value.EnumerateArray())
                {
                    Write(writer, item);
                }

                writer.WriteEndArray();
                break;
            default:
                value.WriteTo(writer);
                break;
        }
    }

    private static string SnakeCase(string key)
    {
        var shown = new StringBuilder(key.Length + 4);
        foreach (var character in key)
        {
            if (char.IsUpper(character))
            {
                shown.Append('_').Append(char.ToLowerInvariant(character));
            }
            else
            {
                shown.Append(character);
            }
        }

        return shown.ToString();
    }

    private static bool IsHidden(Rune rune) => Rune.GetUnicodeCategory(rune) switch
    {
        UnicodeCategory.Control or UnicodeCategory.Format or UnicodeCategory.LineSeparator
            or UnicodeCategory.ParagraphSeparator => true,
        UnicodeCategory.SpaceSeparator => rune.Value != ' ',
        // Blank though Unicode calls them letters, marks or symbols: the joiner, the Hangul and Khmer fillers, the
        // Mongolian and other variation selectors, and the empty Braille cell.
        _ => rune.Value is 0x034F or 0x115F or 0x1160 or 0x17B4 or 0x17B5 or (>= 0x180B and <= 0x180F) or 0x2800 or 0x3164
            or (>= 0xFE00 and <= 0xFE0F) or 0xFFA0 or (>= 0xE0100 and <= 0xE01EF),
    };
}
