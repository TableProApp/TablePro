using System.Globalization;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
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
    Authentication,
    EntraSignIn,
    CredentialProfile,
    PasswordSource,
    DatabaseIndex,
    ConnectionOptions,
    DnsSeedList,
    AuthenticationDatabase,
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
    TlsPrefer,
    TlsRequire,
    TlsVerifyCa,
    TlsVerifyFull,
    AuthPassword,
    AuthWindows,
    AuthEntraId,
    EntraAccessToken,
    EntraBrowser,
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

    // A list of objects, one line per object with every member it holds, since the core approves the list whole.
    public sealed record Lines(IReadOnlyList<IReadOnlyList<ApprovalMember>> Items) : ApprovalValue;
}

// Label null names the member by Key, as the record holds it.
public sealed record ApprovalMember(ApprovalLabel? Label, string Key, ApprovalValue Value);

// From is null for a record new to this PC, which has no value of its own. Label null names the row by Key.
public sealed record ApprovalRow(string Id, ApprovalLabel? Label, string Key, ApprovalValue? From, ApprovalValue To)
{
    // Set when another row of the record reads alike, so each also names its member.
    public string? Member { get; init; }

    // From and To read alike because what changed is a part the page never shows, such as a URL's password.
    public bool ChangedOutOfSight { get; init; }
}

// Title is null for a record with no name.
public sealed record ApprovalItem(
    RecordApproval Record,
    string? Title,
    ApprovalRecordKind Kind,
    bool IsNew,
    IReadOnlyList<ApprovalRow> Rows);

// The changes of one vault. Vault is null while no team has a second one, and for a vault this account was taken out of.
public sealed record ApprovalGroup(TeamVaultRow? Vault, IReadOnlyList<ApprovalItem> Items);

// Engine takes a record's type: a linked engine's display name (tablepro-records, DRIVER_TYPES) or this PC's engine id.
public sealed record ApprovalLookup(Func<string, DatabaseEngine?> Engine)
{
    public static ApprovalLookup None { get; } = new(_ => null);
}

// Only Team Library changes wait (core ADR 0114). Windows connects through the core, so every field it applies shows.
public static class SyncApprovalItems
{
    private const int NameLimit = 80;

    // Values that name a server or URL, which a team member may have typed with a password or token in it.
    private static readonly string[] Destinations =
        ["host", "database", "ssh_config/host", "ssh_config/jump_hosts", "network_options/more_hosts"];

    // Every member of a connection, so one a newer build adds to a team's copy still reads in the form's place.
    private static readonly string[] Order =
    [
        "type", "host", "port", "database", "username", "auth_mode", "credential_profile_id", "credential_reference",
        "redis_database", "network_options", "additional_fields", "ssh_profile_id", "ssh_config", "ssh_route",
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

    // A JSON Pointer (RFC 6901) in snake case: Team Library keeps camel case, and a driver field's id stays as typed.
    public static IReadOnlyList<string> PathOf(string field, string kind)
    {
        ArgumentNullException.ThrowIfNull(field);
        ArgumentNullException.ThrowIfNull(kind);
        var parts = field.Split('/').Skip(1).Select(part => part.Replace("~1", "/", StringComparison.Ordinal)
            .Replace("~0", "~", StringComparison.Ordinal)).ToList();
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

    // Bidirectional and control characters show as their code points, so a value never reads as another.
    public static string Visible(string text, bool keepLineBreaks = false)
    {
        ArgumentNullException.ThrowIfNull(text);
        var shown = new StringBuilder(text.Length);
        foreach (var rune in text.EnumerateRunes())
        {
            if (keepLineBreaks && rune.Value is '\n' or '\r' or '\t')
            {
                shown.Append(rune.ToString());
            }
            else if (IsHidden(rune))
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

    private static ApprovalItem Item(RecordApproval record, ApprovalLookup lookup)
    {
        var kind = record.Record.Kind;
        var recordKind = KindOf(kind);
        var isConnection = recordKind == ApprovalRecordKind.TeamConnection;
        var state = new ConnectionState();
        foreach (var field in record.Fields)
        {
            state.Apply(PathOf(field.Field, kind), Parse(field.Pulled));
        }

        var engine = isConnection && state.Type is { } type ? lookup.Engine(type) : null;
        var rows = new List<ApprovalRow>();
        foreach (var field in record.Fields)
        {
            var path = PathOf(field.Field, kind);
            if (path.Count == 0
                || (record.NewRecord && !SetsSomething(field.Pulled, path))
                || (isConnection && !Shows(path, state, engine)))
            {
                continue;
            }

            if (!record.NewRecord && Unchanged(field.Current, field.Pulled, path))
            {
                continue;
            }

            var (label, key) = LabelOf(path, engine);
            var fileEngine = engine is { DefaultPort: null };
            var from = record.NewRecord ? null : ValueOf(field.Current, path, fileEngine);
            var to = ValueOf(field.Pulled, path, fileEngine);
            rows.Add(new ApprovalRow(field.Field, label, key, from, to)
            {
                ChangedOutOfSight = from is not null && Destinations.Contains(string.Join('/', path)) && Same(from, to),
            });
        }

        return new ApprovalItem(record, Title(record.Name), recordKind, record.NewRecord, Distinct(Ordered(rows, kind), kind));
    }

    private static string? Title(string? name) =>
        name?.Trim() is { Length: > 0 } trimmed ? Cut(Visible(trimmed)) : null;

    private static string Cut(string shown) => shown.Length > NameLimit ? shown[..NameLimit] + "..." : shown;

    // The settings of a connection that decide which of its rows the form shows, from the pulled values.
    private sealed class ConnectionState
    {
        public string? Type { get; set; }

        public bool? SshEnabled { get; set; }

        // Null for a method this app cannot read, which keeps every SSH row in sight.
        public SshAuthMethod? SshAuth { get; set; }

        public TlsMode? Tls { get; set; }

        public bool? Integrated { get; set; }

        // Null with no method pulled, which keeps every preset row in sight.
        public Tunnel? Method { get; set; }

        public TargetKind? Target { get; set; }

        public void Apply(IReadOnlyList<string> path, JsonElement? value)
        {
            var text = value is { ValueKind: JsonValueKind.String } given ? given.GetString() : null;
            switch (path)
            {
                case ["type"]:
                    Type = text;
                    break;
                case ["ssh_config", "enabled"]:
                    SshEnabled = value is { ValueKind: JsonValueKind.True };
                    break;
                case ["ssh_config", "auth_method"]:
                    SshAuth = SshMethod(text);
                    break;
                case ["ssl_config", "mode"]:
                    Tls = TlsModeOf(text);
                    break;
                case ["auth_mode"]:
                    Integrated = text == "kerberos";
                    break;
                case ["tunnel_command", "method"]:
                    Method = text is null ? null : TunnelOf(text);
                    break;
                case ["tunnel_command", "aws_target_kind"]:
                    Target = TargetKindOf(text);
                    break;
            }
        }
    }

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

    // Which pulled values show, by the rules the connection form lays its rows out with. A hidden value still goes with
    // the record's decision; with no engine the type is one this build does not hold, so every value shows.
    private static bool Shows(IReadOnlyList<string> path, ConnectionState state, DatabaseEngine? engine)
    {
        if (engine is null)
        {
            return true;
        }

        var network = engine.DefaultPort is not null;
        var sub = path.Count > 1 ? path[1] : null;
        return path[0] switch
        {
            "host" or "port" or "network_options" => network,
            "username" => network && state.Integrated != true,
            "auth_mode" => engine.AuthModes.Contains(AuthMode.Integrated),
            "redis_database" => engine.Id == "redis",
            "ssh_config" => network && SshShows(sub, state),
            "ssh_profile_id" or "ssh_route" => network && state.SshEnabled != false,
            "ssl_config" => network && SslShows(sub, state, engine),
            "tunnel_command" => network && TunnelShows(sub, state),
            // The macOS drivers' own fields: of them, the core reads SQL Server's sign-in.
            "additional_fields" => IsSignIn(path) && engine.AuthModes.Contains(AuthMode.EntraToken),
            _ => true,
        };
    }

    private static bool IsSignIn(IReadOnlyList<string> path) =>
        path is ["additional_fields", "mssqlAuthMethod" or "entraSignIn"];

    private static bool SshShows(string? sub, ConnectionState state)
    {
        if (sub == "enabled")
        {
            return true;
        }

        if (state.SshEnabled == false)
        {
            return false;
        }

        return sub switch
        {
            "private_key_path" => state.SshAuth is null or SshAuthMethod.PrivateKey,
            "agent_socket_path" => state.SshAuth is null or SshAuthMethod.Agent,
            // The core opens no database file over SSH, so a remote file is never this PC's.
            "remote_file_path" or "remote_file_access" => false,
            _ => true,
        };
    }

    private static bool SslShows(string? sub, ConnectionState state, DatabaseEngine engine)
    {
        var verifies = state.Tls is null or TlsMode.VerifyCa or TlsMode.VerifyFull or TlsMode.Strict;
        return sub switch
        {
            "ca_certificate_path" => verifies,
            "server_name" => verifies && engine.ShowsServerName(state.SshEnabled == true),
            "client_certificate_path" or "client_key_path" => engine.SupportsClientIdentity && state.Tls != TlsMode.Disable,
            _ => true,
        };
    }

    // Only the rows of the preset's method and SSM target kind, the ones the core reads from a team's copy. The core
    // reads any other method as no tunnel, so none of its members show.
    private static bool TunnelShows(string? sub, ConnectionState state)
    {
        if (sub is null or "method")
        {
            return true;
        }

        var ssm = state.Method is null or Tunnel.AwsSsm;
        return sub switch
        {
            "kubernetes_resource" or "kubernetes_namespace" or "kubernetes_context" =>
                state.Method is null or Tunnel.Kubectl,
            "aws_target_kind" or "aws_profile" or "aws_region" => ssm,
            "aws_target" => ssm && (state.Target is null or TargetKind.Instance),
            "aws_tag_key" or "aws_tag_value" => ssm && (state.Target is null or TargetKind.Tag),
            _ => state.Method is null or Tunnel.Kubectl or Tunnel.AwsSsm,
        };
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

    // Nothing to show for a new record: no value, an empty one, or a switch left off.
    private static bool SetsSomething(string? json, IReadOnlyList<string> path)
    {
        var value = Parse(json);
        if (path is ["additional_fields", _])
        {
            return EntryValue(value) is { Length: > 0 };
        }

        return value switch
        {
            null => false,
            { ValueKind: JsonValueKind.Null } => false,
            { ValueKind: JsonValueKind.String } text => text.GetString() is { Length: > 0 },
            { ValueKind: JsonValueKind.False } => false,
            { ValueKind: JsonValueKind.Array } list => list.GetArrayLength() > 0,
            { ValueKind: JsonValueKind.Object } members => members.EnumerateObject().Any(),
            _ => true,
        };
    }

    private static ApprovalValue ValueOf(string? json, IReadOnlyList<string> path, bool fileEngine)
    {
        var parsed = Parse(json);
        if (path is ["additional_fields", _])
        {
            return EntryValue(parsed) switch
            {
                { Length: > 0 } entry when SignInWord(path[1], entry) is { } word => Word(word),
                { Length: > 0 } entry => new ApprovalValue.Text(Visible(entry)),
                { } => Word(ApprovalWord.Empty),
                null => Word(ApprovalWord.NotSet),
            };
        }

        var key = string.Join('/', path);
        return parsed switch
        {
            null or { ValueKind: JsonValueKind.Null } => Word(ApprovalWord.NotSet),
            { ValueKind: JsonValueKind.True } => Word(ApprovalWord.On),
            { ValueKind: JsonValueKind.False } => Word(ApprovalWord.Off),
            { ValueKind: JsonValueKind.Number } number => new ApprovalValue.Text(number.GetRawText()),
            // Empty is not none: a missing host connects to localhost, an empty one nowhere.
            { ValueKind: JsonValueKind.String } text => text.GetString() is { Length: > 0 } given
                ? TextValue(given, key, fileEngine)
                : Word(ApprovalWord.Empty),
            { ValueKind: JsonValueKind.Array } list => ListValue(list, key),
            { } other => new ApprovalValue.Code(Visible(Sorted(other))),
        };
    }

    private static ApprovalWord? SignInWord(string field, string value) => (field, value) switch
    {
        ("mssqlAuthMethod", "sql") => ApprovalWord.AuthPassword,
        ("mssqlAuthMethod", "windows") => ApprovalWord.AuthWindows,
        ("mssqlAuthMethod", "entra") => ApprovalWord.AuthEntraId,
        ("entraSignIn", "token") => ApprovalWord.EntraAccessToken,
        ("entraSignIn", "browser") => ApprovalWord.EntraBrowser,
        _ => null,
    };

    private static ApprovalValue TextValue(string text, string key, bool fileEngine)
    {
        ApprovalWord? word = key switch
        {
            "startup_commands" or "ai_rules" => null,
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
            "ssh_config/auth_method" => SshWord(SshMethod(text)),
            "ssl_config/mode" => TlsWord(TlsModeOf(text)),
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
            "startup_commands" or "ai_rules" => new ApprovalValue.Code(Visible(text, keepLineBreaks: true)),
            "tunnel_command/method" => new ApprovalValue.NotFromTeam(Visible(text)),
            // A team syncs no profiles, so the profile is another device's.
            "ssh_profile_id" or "credential_profile_id" => Word(ApprovalWord.ProfileFromAnotherDevice),
            "host" or "ssh_config/host" => new ApprovalValue.Text(Visible(DestinationText.Shown(text))),
            // A file engine keeps its path there, which may name a file with a # or @ in it.
            "database" => new ApprovalValue.Text(Visible(fileEngine ? DestinationText.ShownFile(text) : DestinationText.Shown(text))),
            _ => new ApprovalValue.Text(Visible(text)),
        };
    }

    // The level a session here runs, as the connection form shows a stricter macOS level (core SafeModeLevel::enforced).
    private static ApprovalWord? SafeModeWord(string level) => level switch
    {
        "silent" => ApprovalWord.SafeModeOff,
        "alert" => ApprovalWord.SafeModeConfirmWrites,
        "alertFull" or "safeMode" or "safeModeFull" or "readOnly" => ApprovalWord.SafeModeReadOnly,
        _ => null,
    };

    private static ApprovalWord? SshWord(SshAuthMethod? method) => method switch
    {
        SshAuthMethod.Agent => ApprovalWord.SshAgent,
        SshAuthMethod.PrivateKey => ApprovalWord.SshPrivateKey,
        SshAuthMethod.Password => ApprovalWord.SshPassword,
        SshAuthMethod.KeyboardInteractive => ApprovalWord.SshKeyboardInteractive,
        _ => null,
    };

    private static ApprovalWord? TlsWord(TlsMode? mode) => mode switch
    {
        TlsMode.Disable => ApprovalWord.TlsDisable,
        TlsMode.Prefer => ApprovalWord.TlsPrefer,
        TlsMode.Require => ApprovalWord.TlsRequire,
        TlsMode.VerifyCa => ApprovalWord.TlsVerifyCa,
        TlsMode.VerifyFull => ApprovalWord.TlsVerifyFull,
        _ => null,
    };

    // Each spelling a build has written: the display name and the older camel case.
    private static SshAuthMethod? SshMethod(string? wire) => Letters(wire) switch
    {
        "sshagent" => SshAuthMethod.Agent,
        "privatekey" => SshAuthMethod.PrivateKey,
        "password" => SshAuthMethod.Password,
        "keyboardinteractive" => SshAuthMethod.KeyboardInteractive,
        _ => null,
    };

    private static TlsMode? TlsModeOf(string? wire) => Letters(wire) switch
    {
        "disabled" or "disable" => TlsMode.Disable,
        "preferred" or "prefer" => TlsMode.Prefer,
        "required" or "require" => TlsMode.Require,
        "verifyca" => TlsMode.VerifyCa,
        "verifyidentity" or "verifyfull" => TlsMode.VerifyFull,
        _ => null,
    };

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

    private static string? Letters(string? wire) =>
        wire is null ? null : new string([.. wire.Where(char.IsLetter).Select(char.ToLowerInvariant)]);

    private static ApprovalValue ListValue(JsonElement list, string key)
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
                .. (key == "network_options/more_hosts" ? texts.Select(DestinationText.Shown) : texts).Select(text => Visible(text)),
            ]);
        }

        if (items.All(item => item.ValueKind == JsonValueKind.Object))
        {
            return new ApprovalValue.Lines([.. items.Select(item => Members(item, key))]);
        }

        return new ApprovalValue.Code(Visible(Sorted(list)));
    }

    // Every member but the item's own id, known ones first, so a change to any of them shows.
    private static List<ApprovalMember> Members(JsonElement item, string key)
    {
        (string Key, ApprovalLabel Label)[] known = key == "ssh_config/jump_hosts"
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
                members.Add(new ApprovalMember(label, name, Member(value, name)));
            }
        }

        foreach (var property in item.EnumerateObject()
                     .Where(property => property.Name != "id" && !known.Any(entry => entry.Key == property.Name))
                     .OrderBy(property => property.Name, StringComparer.Ordinal))
        {
            members.Add(new ApprovalMember(null, Visible(property.Name), Member(property.Value, property.Name)));
        }

        return members;
    }

    private static ApprovalValue Member(JsonElement value, string key) => value.ValueKind switch
    {
        JsonValueKind.Null => Word(ApprovalWord.NotSet),
        JsonValueKind.True => Word(ApprovalWord.On),
        JsonValueKind.False => Word(ApprovalWord.Off),
        JsonValueKind.Number => new ApprovalValue.Text(value.GetRawText()),
        JsonValueKind.String when key == "authMethod" && SshWord(SshMethod(value.GetString())) is { } word =>
            Word(word),
        JsonValueKind.String when key == "host" && value.GetString() is { Length: > 0 } host =>
            new ApprovalValue.Text(Visible(DestinationText.Shown(host))),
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
    private static bool Unchanged(string? current, string? pulled, IReadOnlyList<string> path)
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

        if (path is ["additional_fields", _])
        {
            (a, b) = (EntryOf(a), EntryOf(b));
        }

        // A null member is one the record does not hold, as a merge patch reads it.
        return (Held(a), Held(b)) switch
        {
            ({ } left, { } right) => string.Equals(Sorted(left), Sorted(right), StringComparison.Ordinal),
            (null, null) => true,
            _ => false,
        };
    }

    // A driver field compares by the value its {"id", "value"} entry holds.
    private static JsonElement? EntryOf(JsonElement? value) =>
        value is { ValueKind: JsonValueKind.Object } entry && entry.TryGetProperty("value", out var inner) ? inner : value;

    private static JsonElement? Held(JsonElement? value) => value is { ValueKind: JsonValueKind.Null } ? null : value;

    // A driver field arrives as its {"id", "value"} entry; an older shape may send the bare value.
    private static string? EntryValue(JsonElement? value) => value switch
    {
        { ValueKind: JsonValueKind.Object } entry when entry.TryGetProperty("value", out var inner)
            && inner.ValueKind == JsonValueKind.String => inner.GetString(),
        { ValueKind: JsonValueKind.String } text => text.GetString(),
        _ => null,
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

    private static bool IsHidden(Rune rune) => rune.Value switch
    {
        0x061C or 0x200E or 0x200F or (>= 0x202A and <= 0x202E) or (>= 0x2066 and <= 0x2069) or 0x2028 or 0x2029 => true,
        _ => Rune.GetUnicodeCategory(rune) == UnicodeCategory.Control,
    };
}
