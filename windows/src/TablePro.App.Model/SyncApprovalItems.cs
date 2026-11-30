using System.Globalization;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum ApprovalRecordKind
{
    Connection,
    TeamConnection,
    SshProfile,
    CredentialProfile,
    Settings,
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
    Password,
    AiProvider,
    AiServerAddress,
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
    PasswordPrompt,
    PasswordStored,
    PasswordPgpass,
    AiProviderAnthropic,
    AiProviderOpenAI,
    AiProviderCompatible,
}

public enum ApprovalIntro
{
    Personal,
    Team,
    Both,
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
}

// Title is null for a record with no name.
public sealed record ApprovalItem(
    RecordApproval Record,
    string? Title,
    ApprovalRecordKind Kind,
    bool IsNew,
    bool IsTeam,
    IReadOnlyList<ApprovalRow> Rows);

// What the app knows about the values a record names. Engine takes the record's type, which is each linked engine's
// display name (tablepro-records, DRIVER_TYPES), or this PC's engine id; null for an engine this build does not hold.
public sealed record ApprovalLookup(
    Func<string, DatabaseEngine?> Engine,
    Func<string, SavedConnection?> Connection)
{
    public static ApprovalLookup None { get; } = new(_ => null, _ => null);
}

// The records waiting for the person in the connection form's words, as the macOS app's SyncApprovalPresentation
// lays them out, with the rows the form here shows (docs/decisions/0046-reviewing-changes-that-wait-for-approval.md).
// Windows connects through the core, so every field the core applies to the engine shows.
public static class SyncApprovalItems
{
    private const int NameLimit = 80;
    private const string WindowsSettings = "windows_settings";

    private static readonly string[] Order =
    [
        "type", "host", "port", "database", "username", "auth_mode", "credential_profile_id", "credential_reference",
        "redis_database", "network_options", "additional_fields", "ssh_profile_id", "ssh_config", "ssh_route",
        "ssl_config", "safe_mode_level", "startup_commands", "external_access", "ai_policy", "ai_rules",
        "ai_always_allowed_tools", "auth_method", "private_key_path", "agent_socket_path", "jump_hosts",
        "password_mode", "options",
    ];

    public static IReadOnlyList<ApprovalItem> Items(IReadOnlyList<RecordApproval> records, ApprovalLookup lookup)
    {
        ArgumentNullException.ThrowIfNull(records);
        ArgumentNullException.ThrowIfNull(lookup);
        // Names of the records waiting beside each other, so a profile that arrives with its connection reads by name.
        var pending = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var record in records)
        {
            if (record.Name is { } name)
            {
                pending.TryAdd(record.Record.RecordId.ToLowerInvariant(), name);
            }
        }

        return [.. records.Select(record => Item(record, lookup, pending))];
    }

    // Who made the changes listed: this person's other devices for their library, teammates for Team Library.
    public static ApprovalIntro Intro(bool personal, bool team) => (personal, team) switch
    {
        (true, false) => ApprovalIntro.Personal,
        (false, true) => ApprovalIntro.Team,
        _ => ApprovalIntro.Both,
    };

    public static ApprovalRecordKind KindOf(string kind) => kind switch
    {
        "connection" => ApprovalRecordKind.Connection,
        "library_connection" => ApprovalRecordKind.TeamConnection,
        "ssh_profile" => ApprovalRecordKind.SshProfile,
        "credential_profile" => ApprovalRecordKind.CredentialProfile,
        _ when kind.EndsWith("_settings", StringComparison.Ordinal) => ApprovalRecordKind.Settings,
        _ => ApprovalRecordKind.Other,
    };

    // A JSON Pointer (RFC 6901), in the personal kinds' snake case: the team library keeps camel case keys, and a
    // driver field's id stays as written.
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

    private static ApprovalItem Item(RecordApproval record, ApprovalLookup lookup, IReadOnlyDictionary<string, string> pending)
    {
        var kind = record.Record.Kind;
        var recordKind = KindOf(kind);
        var isConnection = recordKind is ApprovalRecordKind.Connection or ApprovalRecordKind.TeamConnection;
        // This PC's copy of a personal connection with every pulled value laid over it; a team copy has only the pulled.
        var state = recordKind == ApprovalRecordKind.Connection && !record.NewRecord
            && lookup.Connection(record.Record.RecordId) is { } local
            ? ConnectionState.Of(local)
            : new ConnectionState();
        foreach (var field in record.Fields)
        {
            state.Apply(PathOf(field.Field, kind), Parse(field.Pulled));
        }

        var engine = isConnection && state.Type is { } type ? lookup.Engine(type) : null;
        var context = new Context(recordKind, kind, state, engine, pending);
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

            var (label, key) = LabelOf(path, context);
            rows.Add(new ApprovalRow(
                field.Field,
                label,
                key,
                record.NewRecord ? null : ValueOf(field.Current, path, context),
                ValueOf(field.Pulled, path, context)));
        }

        return new ApprovalItem(
            record,
            Title(record.Name),
            recordKind,
            record.NewRecord,
            record.Record.Scope.StartsWith("team", StringComparison.Ordinal),
            Distinct(Ordered(rows, kind), kind));
    }

    private static string? Title(string? name) =>
        name?.Trim() is { Length: > 0 } trimmed ? Cut(Visible(trimmed)) : null;

    private static string Cut(string shown) => shown.Length > NameLimit ? shown[..NameLimit] + "..." : shown;

    private sealed record Context(
        ApprovalRecordKind Kind,
        string Type,
        ConnectionState State,
        DatabaseEngine? Engine,
        IReadOnlyDictionary<string, string> Pending);

    // The settings of a connection that decide which of its rows the form shows: this PC's copy, then the pull's values.
    private sealed class ConnectionState
    {
        public string? Type { get; set; }

        public bool? SshEnabled { get; set; }

        // Null for a method this app cannot read, which keeps every SSH row in sight.
        public SshAuthMethod? SshAuth { get; set; }

        public TlsMode? Tls { get; set; }

        public bool? Integrated { get; set; }

        public static ConnectionState Of(SavedConnection connection) => new()
        {
            Type = connection.EngineId,
            SshEnabled = connection.Ssh is not null,
            SshAuth = connection.Ssh?.Auth,
            Tls = connection.Tls.Mode,
            Integrated = connection.IntegratedAuth,
        };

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
            }
        }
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
            "auth_mode" => engine.SupportsIntegratedAuth,
            "redis_database" => engine.Id == "redis",
            "ssh_config" => network && SshShows(sub, state),
            "ssh_profile_id" or "ssh_route" => network && state.SshEnabled != false,
            "ssl_config" => network && SslShows(sub, state, engine),
            // The macOS drivers' own fields: the core's drivers read none of them.
            "additional_fields" => false,
            _ => true,
        };
    }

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

    private static (ApprovalLabel? Label, string Key) LabelOf(IReadOnlyList<string> path, Context context)
    {
        var verbatim = Visible(string.Join('.', path));
        var label = context.Kind switch
        {
            ApprovalRecordKind.Settings => SettingsLabel(path, context.Type),
            ApprovalRecordKind.SshProfile => SshProfileLabel(path[0]),
            ApprovalRecordKind.CredentialProfile => path[0] switch
            {
                "username" => ApprovalLabel.UserName,
                "password_mode" => ApprovalLabel.Password,
                _ => (ApprovalLabel?)null,
            },
            _ => ConnectionLabel(path, context.Engine),
        };
        if (context.Kind == ApprovalRecordKind.Settings)
        {
            verbatim = Visible(path.Count > 1 && path[0] == "options" ? path[1] : path[0]);
        }
        else if (path is ["additional_fields", var id])
        {
            verbatim = Visible(id);
        }

        return (label, verbatim);
    }

    // The Settings rows of this app's options that wait (core records settings/windows.rs); any other keeps its key.
    private static ApprovalLabel? SettingsLabel(IReadOnlyList<string> path, string type) =>
        type == WindowsSettings && path is ["options", var option]
            ? option switch
            {
                "aiProvider" => ApprovalLabel.AiProvider,
                "compatibleAddress" => ApprovalLabel.AiServerAddress,
                _ => null,
            }
            : null;

    private static ApprovalLabel? SshProfileLabel(string key) => key switch
    {
        "host" => ApprovalLabel.Host,
        "port" => ApprovalLabel.Port,
        "username" => ApprovalLabel.UserName,
        "auth_method" => ApprovalLabel.Authentication,
        "private_key_path" => ApprovalLabel.PrivateKey,
        "agent_socket_path" => ApprovalLabel.AgentSocket,
        "jump_hosts" => ApprovalLabel.JumpHosts,
        _ => null,
    };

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
        return [.. rows.Select((row, index) => (row, index)).OrderBy(pair => Rank(pair.row)).ThenBy(pair => pair.index)
            .Select(pair => pair.row)];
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

    private static ApprovalValue ValueOf(string? json, IReadOnlyList<string> path, Context context)
    {
        var parsed = Parse(json);
        if (path is ["additional_fields", _])
        {
            return EntryValue(parsed) switch
            {
                { Length: > 0 } entry => new ApprovalValue.Text(Visible(entry)),
                { } => Word(ApprovalWord.Empty),
                null => Word(ApprovalWord.NotSet),
            };
        }

        var key = context.Kind == ApprovalRecordKind.Settings ? path[^1] : string.Join('/', path);
        if (context.Type == WindowsSettings && key == "aiProvider")
        {
            return ProviderWord(parsed);
        }

        return parsed switch
        {
            null or { ValueKind: JsonValueKind.Null } => Word(ApprovalWord.NotSet),
            { ValueKind: JsonValueKind.True } => Word(ApprovalWord.On),
            { ValueKind: JsonValueKind.False } => Word(ApprovalWord.Off),
            { ValueKind: JsonValueKind.Number } number => new ApprovalValue.Text(number.GetRawText()),
            // Empty is not none: a missing host connects to localhost, an empty one nowhere.
            { ValueKind: JsonValueKind.String } text => text.GetString() is { Length: > 0 } given
                ? TextValue(given, key, context)
                : Word(ApprovalWord.Empty),
            { ValueKind: JsonValueKind.Array } list => ListValue(list, key),
            { } other => new ApprovalValue.Code(Visible(Sorted(other))),
        };
    }

    private static ApprovalValue TextValue(string text, string key, Context context)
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
            "ssh_config/auth_method" or "auth_method" => SshWord(SshMethod(text)),
            "ssl_config/mode" => TlsWord(TlsModeOf(text)),
            "auth_mode" => text switch
            {
                "password" => ApprovalWord.AuthPassword,
                "kerberos" => ApprovalWord.AuthWindows,
                _ => null,
            },
            "password_mode" => text switch
            {
                "prompt" => ApprovalWord.PasswordPrompt,
                "stored" => ApprovalWord.PasswordStored,
                "pgpass" => ApprovalWord.PasswordPgpass,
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
            // This app shows no profiles, so one reads by name only when it waits beside the connection.
            "ssh_profile_id" or "credential_profile_id" => context.Pending.TryGetValue(text.ToLowerInvariant(), out var name)
                ? new ApprovalValue.Text(Cut(Visible(name)))
                : Word(ApprovalWord.ProfileFromAnotherDevice),
            _ => new ApprovalValue.Text(Visible(text)),
        };
    }

    // No provider is Settings' Off; a name this build does not know shows as sent.
    private static ApprovalValue ProviderWord(JsonElement? value)
    {
        var name = value is { ValueKind: JsonValueKind.String } text ? text.GetString() : null;
        return name switch
        {
            null => Word(ApprovalWord.Off),
            nameof(AiProvider.Anthropic) => Word(ApprovalWord.AiProviderAnthropic),
            nameof(AiProvider.OpenAI) => Word(ApprovalWord.AiProviderOpenAI),
            nameof(AiProvider.OpenAICompatible) => Word(ApprovalWord.AiProviderCompatible),
            _ => new ApprovalValue.Text(Visible(name)),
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
            return new ApprovalValue.Texts([.. items.Select(item => Visible(item.GetString() ?? string.Empty))]);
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
        (string Key, ApprovalLabel Label)[] known = key is "ssh_config/jump_hosts" or "jump_hosts"
            ?
            [
                ("username", ApprovalLabel.UserName),
                ("host", ApprovalLabel.Host),
                ("port", ApprovalLabel.Port),
                ("auth_method", ApprovalLabel.Authentication),
                ("authMethod", ApprovalLabel.Authentication),
                ("private_key_path", ApprovalLabel.PrivateKey),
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
        JsonValueKind.String when key is "auth_method" or "authMethod" && SshWord(SshMethod(value.GetString())) is { } word =>
            Word(word),
        JsonValueKind.String => value.GetString() is { Length: > 0 } text
            ? new ApprovalValue.Text(Visible(text))
            : Word(ApprovalWord.Empty),
        _ => new ApprovalValue.Text(Visible(Sorted(value))),
    };

    private static ApprovalValue.Word Word(ApprovalWord word) => new(word);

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
