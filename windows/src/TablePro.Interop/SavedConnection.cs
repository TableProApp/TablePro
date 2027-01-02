using System.Text;

namespace TablePro.Interop;

public enum TlsMode
{
    Disable,
    Prefer,
    Require,
    VerifyFull,
    Strict,

    // Stored for a connection another app saved; no engine connects with it yet.
    VerifyCa,
}

// The core's TlsMode::BY_STRICTNESS: each mode checks at least what the one before it does.
public static class TlsModes
{
    private static readonly TlsMode[] ByStrictness =
        [TlsMode.Disable, TlsMode.Prefer, TlsMode.Require, TlsMode.VerifyCa, TlsMode.VerifyFull, TlsMode.Strict];

    public static int Strictness(TlsMode mode) => Array.IndexOf(ByStrictness, mode);

    // The weakest offered mode at least as strict as mode, or the strictest offered when none is, so a form never weakens one.
    public static TlsMode AtLeastIn(TlsMode mode, IReadOnlyList<TlsMode> offered)
    {
        ArgumentNullException.ThrowIfNull(offered);
        var stricter = offered.Where(candidate => Strictness(candidate) >= Strictness(mode)).ToList();
        if (stricter.Count > 0)
        {
            return stricter.MinBy(Strictness);
        }

        return offered.Count > 0 ? offered.MaxBy(Strictness) : mode;
    }
}

public enum SafeMode
{
    Off,
    ConfirmWrites,
    ReadOnly,
}

public enum SshAuthMethod
{
    Agent,
    PrivateKey,
    Password,
    KeyboardInteractive,
}

// What an Oracle connection signs in as.
public enum OracleRole
{
    Normal,
    SysDba,
    SysOper,
}

public enum AuthMode
{
    Password,

    // The signed-in Windows account.
    Integrated,

    // A Microsoft Entra ID access token, kept where the password is.
    EntraToken,
}

// Oracle's own network encryption, for a connection without TLS.
public enum OracleEncryption
{
    Accepted,
    Requested,
    Required,
    Rejected,
}

// NamesSid: the connection's database is a SID, not a service name.
public sealed record OracleLogin(
    bool NamesSid,
    OracleRole Role,
    OracleEncryption Encryption = OracleEncryption.Accepted);

public sealed record TlsSettings(
    TlsMode Mode,
    string? CaFile = null,
    string? ClientCertificate = null,
    string? ClientKey = null,
    string? ServerName = null)
{
    public static TlsSettings Disabled { get; } = new(TlsMode.Disable);
}

public sealed record SshSettings(
    string Host,
    int? Port,
    string? UserName,
    IReadOnlyList<string> JumpHosts,
    SshAuthMethod Auth,
    string? KeyPath = null,
    bool KeyHasPassphrase = false);

// Saving keeps the core's fields this record leaves out. Id is null until saved; Database is a file engine's path.
public sealed record SavedConnection(
    Guid? Id,
    string Name,
    string EngineId,
    string Host,
    int Port,
    string Database,
    string UserName,
    TlsSettings Tls,
    SafeMode SafeMode = SafeMode.Off,
    AuthMode AuthMode = AuthMode.Password,
    SshSettings? Ssh = null,
    int? QueryTimeoutSeconds = null,
    string? Color = null,
    Guid? GroupId = null,
    DateTimeOffset? LastOpened = null)
{
    // Read only: a save keeps the stored tags, which change through ConnectionLibrary.TagAsync.
    public IReadOnlyList<Guid> Tags { get; init; } = [];

    // Always set on a connection read back; null on a save keeps the stored one, Ask for a new connection.
    public AiPolicy? AiPolicy { get; init; }

    // Always set on a connection read back; null on a save keeps the stored one, ReadOnly for a new connection.
    public ExternalAccess? ExternalAccess { get; init; }

    // Read back, the project it shows in: its top-level group's when grouped. On a save it places a connection with
    // no group, and null keeps the stored one.
    public Guid? ProjectId { get; init; }

    // Off TablePro Sync; set in a snapshot, null from a save, and null on a save keeps the stored flag.
    public bool? LocalOnly { get; init; }

    // How long the whole connect may take, 1 to 600 seconds; null for the core's own bounds. A save writes it as given.
    public int? ConnectTimeoutSeconds { get; init; }

    // Whether SQL may reach files outside the database. Null on a save keeps the stored choice, off for a new connection.
    public bool? AllowsFileAccess { get; init; }

    // On a save, the file an edit was filled with: one still on it keeps the file the connection opens by then.
    public string? EditedFrom { get; init; }

    // Set on an Oracle connection read back, null for another engine; null on a save keeps the stored one.
    public OracleLogin? Oracle { get; init; }

    // The engine the record names when it opens with another engine's driver, such as "MariaDB" on "mysql".
    // Null on a save keeps the stored one while the driver stays the same.
    public string? RecordedType { get; init; }
}

// A null secret keeps what is stored; an empty one is stored as empty, for a server that takes none.
public sealed record ConnectionSecrets(
    string? DatabasePassword = null,
    string? SshPassword = null,
    string? SshPassphrase = null)
{
    public static ConnectionSecrets None { get; } = new();

    // A record's ToString prints every property, so a log line or an assert message would carry the passwords.
    private bool PrintMembers(StringBuilder builder)
    {
        builder.Append("DatabasePassword = ").Append(Redaction.Of(DatabasePassword));
        builder.Append(", SshPassword = ").Append(Redaction.Of(SshPassword));
        builder.Append(", SshPassphrase = ").Append(Redaction.Of(SshPassphrase));
        return true;
    }
}

public sealed record ConnectionGroup(Guid Id, string Name, Guid? ParentId, int Order, string? Color)
{
    // The project it shows in, which its top-level group names.
    public Guid? ProjectId { get; init; }
}

// All connections is no project and has no record. Color is one of the connection colours' ids, or null.
public sealed record ConnectionProject(Guid Id, string Name, int Order, string? Color);

// A label several connections share. Color is one of the connection colours' ids.
// Color is null for a tag with no colour, which the macOS app can hold.
public sealed record ConnectionTag(Guid Id, string Name, string? Color);

// Connections come in each group's order, groups depth first in each parent's order, tags in the order they were made.
public sealed record LibrarySnapshot(
    IReadOnlyList<SavedConnection> Connections,
    IReadOnlyList<ConnectionGroup> Groups,
    IReadOnlyList<Guid> Favorites,
    IReadOnlyList<Guid> Recent)
{
    public IReadOnlyList<ConnectionTag> Tags { get; init; } = [];

    // Every project in its order, whatever the scope.
    public IReadOnlyList<ConnectionProject> Projects { get; init; } = [];

    // The project the lists are narrowed to; null for all connections, also when the id asked for names no project.
    public Guid? Scope { get; init; }
}

// ConnectionIds: the saved connections the file wrote, added or updated, once each in file order (core 0057).
public sealed record ImportSummary(int Added, int Updated, IReadOnlyList<Guid> ConnectionIds);

public sealed record ParsedConnectionUrl(
    string EngineId,
    string Host,
    int? Port,
    string UserName,
    string? Password,
    string Database,
    TlsMode? TlsMode,
    string? CaFile = null,
    string? ClientCertificate = null,
    string? ClientKey = null,
    string? ServerName = null)
{
    private bool PrintMembers(StringBuilder builder)
    {
        builder.Append("EngineId = ").Append(EngineId);
        builder.Append(", Host = ").Append(Host);
        builder.Append(", Port = ").Append(Port);
        builder.Append(", UserName = ").Append(UserName);
        builder.Append(", Password = ").Append(Redaction.Of(Password));
        builder.Append(", Database = ").Append(Database);
        builder.Append(", TlsMode = ").Append(TlsMode);
        builder.Append(", CaFile = ").Append(CaFile);
        builder.Append(", ClientCertificate = ").Append(ClientCertificate);
        builder.Append(", ClientKey = ").Append(ClientKey);
        builder.Append(", ServerName = ").Append(ServerName);
        return true;
    }
}

// Null prints as nothing, as a record prints any null property.
internal static class Redaction
{
    public static string? Of(string? secret) => secret is null ? null : "[REDACTED]";
}
