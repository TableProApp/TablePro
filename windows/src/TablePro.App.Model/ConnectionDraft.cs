using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum FormField
{
    Host,
    Port,
    Database,
    File,
    Token,
    TlsMode,
    SshHost,
    SshPort,
    SshKey,
    JumpHosts,
    CaFile,
    ClientCertificate,
    ClientKey,
    Timeout,
    ConnectTimeout,
}

public enum FieldProblem
{
    Required,
    NotANumber,
    OutOfRange,
    NotAbsolute,

    // A path with a lone surrogate, which the core cannot be handed (Utf8Text).
    NotText,

    // The core refused the text, as a connect would.
    Invalid,
}

public sealed record FieldError(FormField Field, FieldProblem Problem);

// Numbers stay text as typed, so Validate can name the field that does not parse.
public sealed class ConnectionDraft
{
    public const int MaxQueryTimeoutSeconds = 86_400;

    // The Mac's range for a connect timeout, which the core keeps too.
    public const int MinConnectTimeoutSeconds = 1;
    public const int MaxConnectTimeoutSeconds = 600;

    private SshSettings? _savedSsh;
    private AuthMode? _savedAuthMode;

    // The record's own, which a save leaves as it was unless the form changed it.
    private AiPolicy? _savedAiPolicy;
    private ExternalAccess? _savedExternalAccess;
    private bool? _savedLocalOnly;
    private bool? _savedFileAccess;
    private string? _savedDatabase;
    private string? _fileWithAccess;

    public Guid? Id { get; set; }

    public string EngineId { get; set; } = string.Empty;

    public string? RecordedType { get; set; }

    public bool IsFileEngine { get; set; }

    // The file engines the form has a key field for.
    public bool OpensEncryptedFiles { get; set; }

    public bool DatabaseRequired { get; set; }

    public bool OffersOracleLogin { get; set; }

    public bool SupportsClientIdentity { get; set; }

    public ServerNameOverride ServerNameOverride { get; set; } = ServerNameOverride.Unsupported;

    public string Name { get; set; } = string.Empty;

    public string Host { get; set; } = string.Empty;

    public string Port { get; set; } = string.Empty;

    // A file engine's is a path, whose name can start or end with a space, so only a server's database is trimmed.
    public string Database
    {
        get;
        set
        {
            field = value;
            // Access is given to one file, so another starts without it.
            if (_fileWithAccess is { } file && value != file)
            {
                AllowsFileAccess = false;
            }
        }
    } = string.Empty;

    // For Oracle, whether the database is a SID rather than a service name.
    public bool NamesSid { get; set; }

    public OracleRole OracleRole { get; set; } = OracleRole.Normal;
    public OracleEncryption OracleEncryption { get; set; } = OracleEncryption.Accepted;

    public string UserName { get; set; } = string.Empty;

    public AuthMode AuthMode { get; set; }

    // Left empty while editing, the stored password stays. For an engine that encrypts its files, the key; for a sign-in
    // with an access token, the token.
    public string Password { get; set; } = string.Empty;

    public bool UseSsh { get; set; }

    public string SshHost { get; set; } = string.Empty;

    public string SshPort { get; set; } = string.Empty;

    public string SshUserName { get; set; } = string.Empty;

    public SshAuthMethod SshAuth { get; set; } = SshAuthMethod.Agent;

    public string SshKeyPath { get; set; } = string.Empty;

    public string SshPassword { get; set; } = string.Empty;

    // As OpenSSH's -J takes them, user@host:port separated by commas, and saved as one entry the way Linux saves it.
    public string JumpHosts { get; set; } = string.Empty;

    public TlsMode TlsMode { get; set; } = TlsMode.Disable;

    // A saved connection's mode was picked when it was saved; a new one follows the engine's default until the user picks.
    public bool TlsModeChosen { get; set; }

    public string CaFile { get; set; } = string.Empty;

    public string ServerName { get; set; } = string.Empty;

    public string ClientCertificate { get; set; } = string.Empty;

    public string ClientKey { get; set; } = string.Empty;

    public SafeMode SafeMode { get; set; } = SafeMode.Off;

    // What the AI assistant may send from the connection; a new one starts at Ask, as the core saves it.
    public AiPolicy AiPolicy { get; set; } = AiPolicy.Ask;

    // What MCP clients and the tablepro command may do with it; a new one starts at ReadOnly, as the core saves it.
    public ExternalAccess ExternalAccess { get; set; } = ExternalAccess.ReadOnly;

    // Kept on this computer and off TablePro Sync, as the Mac's Local Only.
    public bool LocalOnly { get; set; }

    // DuckDB runs inside the app, so its SQL can reach this computer's files; a new connection keeps it to its own.
    public bool OffersFileAccess { get; set; }

    public bool AllowsFileAccess
    {
        get;
        set
        {
            field = value;
            _fileWithAccess = value ? Database : null;
        }
    }

    public string Timeout { get; set; } = string.Empty;

    // Seconds for the whole connect, as the Mac's Connect Timeout; empty leaves the core's own bounds.
    public string ConnectTimeout { get; set; } = string.Empty;

    public string? Color { get; set; }

    public Guid? GroupId { get; set; }

    // Where a new connection with no group lands; null on an edit keeps the project it is in.
    public Guid? ProjectId { get; set; }

    public DateTimeOffset? LastOpened { get; set; }

    public bool IsNew => Id is null;

    // The saved connection signed in to SSH with a password, which a save keeps while the field is empty.
    public bool KeepsSshPassword => _savedSsh is { Auth: SshAuthMethod.Password };

    // Whether an empty field keeps the stored secret under a sign-in: a password never goes out as a token, nor a token
    // as a password.
    public bool KeepsPassword(AuthMode mode) =>
        !IsNew && (mode == AuthMode.EntraToken) == (_savedAuthMode == AuthMode.EntraToken);

    public bool VerifiesCertificate => TlsMode is TlsMode.VerifyCa or TlsMode.VerifyFull or TlsMode.Strict;

    public bool UsesClientIdentity => SupportsClientIdentity && TlsMode != TlsMode.Disable;

    // MySQL checks the host it dials, so another name works only where the dial goes through an SSH forward.
    public bool ShowsServerName => VerifiesCertificate && ServerNameOverride switch
    {
        ServerNameOverride.AnyRoute => true,
        ServerNameOverride.SshForwardOnly => UseSsh,
        _ => false,
    };

    public static ConnectionDraft New(DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(engine);
        return new ConnectionDraft
        {
            EngineId = engine.Id,
            IsFileEngine = engine.DefaultPort is null,
            OpensEncryptedFiles = engine.OpensEncryptedFiles,
            DatabaseRequired = engine.DatabaseRequired,
            OffersOracleLogin = engine.OffersOracleLogin,
            SupportsClientIdentity = engine.SupportsClientIdentity,
            ServerNameOverride = engine.ServerNameOverride,
            OffersFileAccess = engine.OffersFileAccess,
            Host = engine.DefaultPort is null ? string.Empty : "localhost",
            Port = engine.DefaultPort?.ToString(CultureInfo.InvariantCulture) ?? string.Empty,
            TlsMode = engine.NewConnectionTls(engine.DefaultPort),
        };
    }

    // A new connection with what the URL names, the way the engine chooser's From connection URL fills one.
    public static ConnectionDraft FromUrl(ParsedConnectionUrl url, DatabaseEngine engine, string? rawUrl = null)
    {
        var draft = New(engine);
        draft.Apply(url, engine);
        draft.RecordedType = EngineCatalog.RecordedTypeForUrl(rawUrl) ?? draft.RecordedType;
        return draft;
    }

    // For a file opened with no saved connection of the person's to hold the choice, at the level its tabs run under.
    public static ConnectionDraft AllowingFileAccess(string path, DatabaseEngine engine, SafeMode safeMode)
    {
        var draft = New(engine);
        draft.SafeMode = safeMode;
        draft.Database = path;
        draft.AllowsFileAccess = draft.OffersFileAccess;
        return draft;
    }

    public static ConnectionDraft From(SavedConnection connection, DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(connection);
        ArgumentNullException.ThrowIfNull(engine);
        return new ConnectionDraft
        {
            _savedSsh = connection.Ssh,
            _savedAuthMode = connection.AuthMode,
            Id = connection.Id,
            EngineId = connection.EngineId,
            RecordedType = connection.RecordedType,
            IsFileEngine = engine.DefaultPort is null,
            OpensEncryptedFiles = engine.OpensEncryptedFiles,
            DatabaseRequired = engine.DatabaseRequired,
            OffersOracleLogin = engine.OffersOracleLogin,
            SupportsClientIdentity = engine.SupportsClientIdentity,
            ServerNameOverride = engine.ServerNameOverride,
            OffersFileAccess = engine.OffersFileAccess,
            Name = connection.Name,
            Host = connection.Host,
            Port = connection.Port > 0 ? connection.Port.ToString(CultureInfo.InvariantCulture) : string.Empty,
            Database = connection.Database,
            NamesSid = connection.Oracle?.NamesSid ?? false,
            OracleRole = connection.Oracle?.Role ?? OracleRole.Normal,
            OracleEncryption = connection.Oracle?.Encryption ?? OracleEncryption.Accepted,
            AllowsFileAccess = connection.AllowsFileAccess ?? false,
            UserName = connection.UserName,
            AuthMode = connection.AuthMode,
            UseSsh = connection.Ssh is not null,
            SshHost = connection.Ssh?.Host ?? string.Empty,
            SshPort = connection.Ssh?.Port?.ToString(CultureInfo.InvariantCulture) ?? string.Empty,
            SshUserName = connection.Ssh?.UserName ?? string.Empty,
            SshAuth = connection.Ssh?.Auth ?? SshAuthMethod.Agent,
            SshKeyPath = connection.Ssh?.KeyPath ?? string.Empty,
            JumpHosts = string.Join(", ", connection.Ssh?.JumpHosts ?? []),
            TlsMode = connection.Tls.Mode,
            TlsModeChosen = true,
            CaFile = connection.Tls.CaFile ?? string.Empty,
            ServerName = connection.Tls.ServerName ?? string.Empty,
            ClientCertificate = connection.Tls.ClientCertificate ?? string.Empty,
            ClientKey = connection.Tls.ClientKey ?? string.Empty,
            SafeMode = connection.SafeMode,
            AiPolicy = connection.AiPolicy ?? AiPolicy.Ask,
            _savedAiPolicy = connection.AiPolicy,
            ExternalAccess = connection.ExternalAccess ?? ExternalAccess.ReadOnly,
            _savedExternalAccess = connection.ExternalAccess,
            LocalOnly = connection.LocalOnly ?? false,
            _savedLocalOnly = connection.LocalOnly,
            _savedFileAccess = connection.AllowsFileAccess,
            _savedDatabase = connection.Database,
            Timeout = connection.QueryTimeoutSeconds?.ToString(CultureInfo.InvariantCulture) ?? string.Empty,
            ConnectTimeout = connection.ConnectTimeoutSeconds?.ToString(CultureInfo.InvariantCulture) ?? string.Empty,
            Color = connection.Color,
            GroupId = connection.GroupId,
            LastOpened = connection.LastOpened,
        };
    }

    public void Apply(ParsedConnectionUrl url, DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(url);
        ArgumentNullException.ThrowIfNull(engine);
        EngineId = url.EngineId;
        IsFileEngine = engine.DefaultPort is null;
        OpensEncryptedFiles = engine.OpensEncryptedFiles;
        DatabaseRequired = engine.DatabaseRequired;
        OffersOracleLogin = engine.OffersOracleLogin;
        SupportsClientIdentity = engine.SupportsClientIdentity;
        ServerNameOverride = engine.ServerNameOverride;
        OffersFileAccess = engine.OffersFileAccess;
        Host = url.Host;
        Port = (url.Port ?? engine.DefaultPort)?.ToString(CultureInfo.InvariantCulture) ?? string.Empty;
        UserName = url.UserName;
        Password = url.Password ?? Password;
        // A URL names a service.
        Database = url.Database;
        NamesSid = false;
        // A mode the engine lacks, such as sslmode=prefer on SQL Server, leaves the engine's default.
        if (url.TlsMode is { } mode && engine.SupportedTlsModes.Contains(mode))
        {
            TlsMode = mode;
            TlsModeChosen = true;
        }
        else
        {
            TlsModeChosen = false;
            FollowTlsDefault(engine);
        }

        CaFile = url.CaFile ?? CaFile;
        ClientCertificate = url.ClientCertificate ?? ClientCertificate;
        ClientKey = url.ClientKey ?? ClientKey;
        ServerName = url.ServerName ?? ServerName;
    }

    public void FollowTlsDefault(DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(engine);
        var start = engine.NewConnectionTls(ParsePort(Port));
        if (!TlsModeChosen)
        {
            TlsMode = start;
        }
        else if (!engine.SupportedTlsModes.Contains(TlsMode))
        {
            // Verify CA from a Mac, say: never weaker, and still chosen so a port change cannot weaken it.
            TlsMode = TlsModes.Strictness(start) >= TlsModes.Strictness(TlsMode)
                ? start
                : TlsModes.AtLeastIn(TlsMode, engine.SupportedTlsModes);
        }
    }

    public IReadOnlyList<FieldError> Validate()
    {
        var errors = new List<FieldError>();
        if (IsFileEngine)
        {
            if (string.IsNullOrWhiteSpace(Database))
            {
                errors.Add(new FieldError(FormField.File, FieldProblem.Required));
            }
            else if (!Utf8Text.CanEncode(Database))
            {
                errors.Add(new FieldError(FormField.File, FieldProblem.NotText));
            }
            else if (!System.IO.Path.IsPathFullyQualified(Database))
            {
                errors.Add(new FieldError(FormField.File, FieldProblem.NotAbsolute));
            }

            CheckTimeouts(errors);
            return errors;
        }

        if (string.IsNullOrWhiteSpace(Host))
        {
            errors.Add(new FieldError(FormField.Host, FieldProblem.Required));
        }

        CheckPort(errors, FormField.Port, Port, required: true);
        if (DatabaseRequired && string.IsNullOrWhiteSpace(Database))
        {
            errors.Add(new FieldError(FormField.Database, FieldProblem.Required));
        }

        CheckToken(errors);
        if (UseSsh)
        {
            if (string.IsNullOrWhiteSpace(SshHost))
            {
                errors.Add(new FieldError(FormField.SshHost, FieldProblem.Required));
            }

            CheckPort(errors, FormField.SshPort, SshPort, required: false);
            if (SshAuth == SshAuthMethod.PrivateKey && string.IsNullOrWhiteSpace(SshKeyPath))
            {
                errors.Add(new FieldError(FormField.SshKey, FieldProblem.Required));
            }
            else if (SshAuth == SshAuthMethod.PrivateKey)
            {
                CheckText(errors, FormField.SshKey, SshKeyPath);
            }
        }

        if (VerifiesCertificate)
        {
            CheckText(errors, FormField.CaFile, CaFile);
        }

        if (UsesClientIdentity && (string.IsNullOrWhiteSpace(ClientCertificate) != string.IsNullOrWhiteSpace(ClientKey)))
        {
            errors.Add(new FieldError(FormField.ClientKey, FieldProblem.Required));
        }
        else if (UsesClientIdentity)
        {
            CheckText(errors, FormField.ClientCertificate, ClientCertificate);
            CheckText(errors, FormField.ClientKey, ClientKey);
        }

        CheckTimeouts(errors);
        return errors;
    }

    // Whether the two hold the same text and choices, so that closing one opened as the other loses nothing. The group
    // is left out: the form lists the groups after it opens.
    public bool HoldsTheSameAs(ConnectionDraft other)
    {
        ArgumentNullException.ThrowIfNull(other);
        return Enumerable.SequenceEqual(Held(), other.Held());
    }

    private object?[] Held() =>
    [
        Name, Host, Port, Database, NamesSid, OracleRole, OracleEncryption, UserName, AuthMode, Password,
        UseSsh, SshHost, SshPort, SshUserName, SshAuth, SshKeyPath, SshPassword, JumpHosts,
        TlsMode, CaFile, ServerName, ClientCertificate, ClientKey,
        SafeMode, AiPolicy, ExternalAccess, LocalOnly, AllowsFileAccess, Timeout, ConnectTimeout, Color, RecordedType,
    ];

    // The name a save gives the connection.
    public string SavedName => string.IsNullOrWhiteSpace(Name) ? SuggestedName() : Name.Trim();

    public string SuggestedName()
    {
        if (IsFileEngine)
        {
            var file = System.IO.Path.GetFileNameWithoutExtension(Database.Trim());
            return string.IsNullOrEmpty(file) ? EngineId : file;
        }

        var host = Host.Trim();
        var database = Database.Trim();
        var fallback = EngineCatalog.DisplayId(EngineId, RecordedType);
        return database.Length > 0 && host.Length > 0 ? $"{database}@{host}" : host.Length > 0 ? host : fallback;
    }

    // Call after Validate found nothing.
    public SavedConnection ToConnection()
    {
        var name = SavedName;
        if (IsFileEngine)
        {
            return new SavedConnection(
                Id, name, EngineId, string.Empty, 0, Database, string.Empty, TlsSettings.Disabled,
                SafeMode, QueryTimeoutSeconds: Seconds(Timeout), Color: Color, GroupId: GroupId, LastOpened: LastOpened)
            {
                AiPolicy = ChosenAiPolicy(),
                ExternalAccess = ChosenExternalAccess(),
                ProjectId = ProjectId,
                LocalOnly = ChosenLocalOnly(),
                ConnectTimeoutSeconds = Seconds(ConnectTimeout),
                AllowsFileAccess = ChosenFileAccess(),
                EditedFrom = _savedDatabase,
                RecordedType = RecordedType,
            };
        }

        return new SavedConnection(
            Id,
            name,
            EngineId,
            Host.Trim(),
            ParsePort(Port) ?? 0,
            Database.Trim(),
            UserName.Trim(),
            new TlsSettings(
                TlsMode,
                VerifiesCertificate ? Blank(CaFile) : null,
                UsesClientIdentity ? Blank(ClientCertificate) : null,
                UsesClientIdentity ? Blank(ClientKey) : null,
                ShowsServerName ? Blank(ServerName) : null),
            SafeMode,
            AuthMode: AuthMode,
            Ssh: UseSsh
                ? new SshSettings(
                    SshHost.Trim(),
                    ParsePort(SshPort),
                    Blank(SshUserName),
                    JumpHostList(),
                    SshAuth,
                    SshAuth == SshAuthMethod.PrivateKey ? Blank(SshKeyPath) : null,
                    SshAuth == SshAuthMethod.PrivateKey && _savedSsh is { KeyHasPassphrase: true }
                        && string.Equals(_savedSsh.KeyPath, Blank(SshKeyPath), StringComparison.Ordinal))
                : null,
            QueryTimeoutSeconds: Seconds(Timeout),
            Color: Color,
            GroupId: GroupId,
            LastOpened: LastOpened)
        {
            AiPolicy = ChosenAiPolicy(),
            ExternalAccess = ChosenExternalAccess(),
            ProjectId = ProjectId,
            LocalOnly = ChosenLocalOnly(),
            ConnectTimeoutSeconds = Seconds(ConnectTimeout),
            Oracle = OffersOracleLogin ? new OracleLogin(NamesSid, OracleRole, OracleEncryption) : null,
            RecordedType = RecordedType,
        };
    }

    private AiPolicy? ChosenAiPolicy() => AiPolicy == (_savedAiPolicy ?? AiPolicy.Ask) ? _savedAiPolicy : AiPolicy;

    private ExternalAccess? ChosenExternalAccess() =>
        ExternalAccess == (_savedExternalAccess ?? ExternalAccess.ReadOnly) ? _savedExternalAccess : ExternalAccess;

    // As on the Mac, only while a service syncs; a team's copy goes to its team, so the switch would do nothing there.
    public static bool OffersLocalOnly(SyncProvider provider, bool teamCopy) =>
        provider == SyncProvider.TableProSync && !teamCopy;

    // Unchanged, the save sends nothing, so an exclusion made from the list while the form was open stands.
    private bool? ChosenLocalOnly() => LocalOnly == (_savedLocalOnly ?? false) ? null : LocalOnly;

    // Unchanged for the same file, access allowed or taken back elsewhere while the form was open stands.
    private bool? ChosenFileAccess() =>
        OffersFileAccess && (AllowsFileAccess != _savedFileAccess || Database != _savedDatabase)
            ? AllowsFileAccess
            : null;

    // The name, colour, group, AI policy and Local only are nothing a connect reads, so a connect under way goes on.
    public static bool ChangesConnect(SavedConnection before, SavedConnection after)
    {
        ArgumentNullException.ThrowIfNull(before);
        ArgumentNullException.ThrowIfNull(after);
        var ssh = after.Ssh is { } now && before.Ssh is { } was
            && now.JumpHosts.SequenceEqual(was.JumpHosts, StringComparer.Ordinal)
            ? now with { JumpHosts = was.JumpHosts }
            : after.Ssh;
        return after with
        {
            Name = before.Name,
            Color = before.Color,
            GroupId = before.GroupId,
            LastOpened = before.LastOpened,
            Tags = before.Tags,
            AiPolicy = before.AiPolicy,
            ExternalAccess = before.ExternalAccess,
            LocalOnly = before.LocalOnly,
            AllowsFileAccess = after.AllowsFileAccess ?? before.AllowsFileAccess,
            EditedFrom = before.EditedFrom,
            Ssh = ssh,
        } != before;
    }

    // The key the form gives a file: null when none was typed, which keeps a stored one, or when the engine takes none.
    public string? Key => OpensEncryptedFiles && Password.Length > 0 ? Password : null;

    // A new connection saves even an empty password, for a server that takes none; an edit keeps the stored one.
    public ConnectionSecrets Secrets()
    {
        if (IsFileEngine)
        {
            return new ConnectionSecrets(Key);
        }

        var sshPassword = UseSsh && SshAuth == SshAuthMethod.Password && (IsNew || SshPassword.Length > 0)
            ? SshPassword
            : null;
        return new ConnectionSecrets(PasswordToStore(), sshPassword);
    }

    // The core drops a stored password or token as the connection moves to the other, so an empty field is a login with
    // no password, as on a new connection.
    private string? PasswordToStore() =>
        AuthMode == AuthMode.Integrated || (KeepsPassword(AuthMode) && Password.Length == 0) ? null : Password;

    // A list left as it was shown keeps its stored entries, so an import's several entries are not counted as an edit.
    private IReadOnlyList<string> JumpHostList()
    {
        if (_savedSsh is { } saved
            && string.Equals(string.Join(", ", saved.JumpHosts), JumpHosts, StringComparison.Ordinal))
        {
            return saved.JumpHosts;
        }

        return Blank(JumpHosts) is { } list ? [list] : [];
    }

    // The core's rules for a token, checked here so that the form names the field.
    private void CheckToken(List<FieldError> errors)
    {
        if (AuthMode != AuthMode.EntraToken)
        {
            return;
        }

        var token = Password.Trim();
        if (token.Length == 0 && (Password.Length > 0 || !KeepsPassword(AuthMode)))
        {
            errors.Add(new FieldError(FormField.Token, FieldProblem.Required));
        }
        else if (token.Any(letter => letter is <= ' ' or > '~'))
        {
            errors.Add(new FieldError(FormField.Token, FieldProblem.Invalid));
        }

        if (TlsMode is TlsMode.Disable or TlsMode.Prefer)
        {
            errors.Add(new FieldError(FormField.TlsMode, FieldProblem.Invalid));
        }
    }

    // A file the core reads by a name it cannot be handed would be another file (Utf8Text).
    private static void CheckText(List<FieldError> errors, FormField field, string path)
    {
        if (!Utf8Text.CanEncode(path))
        {
            errors.Add(new FieldError(field, FieldProblem.NotText));
        }
    }

    private static void CheckPort(List<FieldError> errors, FormField field, string text, bool required)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            if (required)
            {
                errors.Add(new FieldError(field, FieldProblem.Required));
            }

            return;
        }

        if (!int.TryParse(text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out var port))
        {
            errors.Add(new FieldError(field, FieldProblem.NotANumber));
        }
        else if (port is < 1 or > 65_535)
        {
            errors.Add(new FieldError(field, FieldProblem.OutOfRange));
        }
    }

    private void CheckTimeouts(List<FieldError> errors)
    {
        CheckSeconds(errors, FormField.Timeout, Timeout, 0, MaxQueryTimeoutSeconds);
        CheckSeconds(errors, FormField.ConnectTimeout, ConnectTimeout, MinConnectTimeoutSeconds, MaxConnectTimeoutSeconds);
    }

    private static void CheckSeconds(List<FieldError> errors, FormField field, string text, int min, int max)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            return;
        }

        if (!int.TryParse(text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out var seconds))
        {
            errors.Add(new FieldError(field, FieldProblem.NotANumber));
        }
        else if (seconds < min || seconds > max)
        {
            errors.Add(new FieldError(field, FieldProblem.OutOfRange));
        }
    }

    private static int? Seconds(string text) =>
        int.TryParse(text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out var seconds) ? seconds : null;

    private static int? ParsePort(string text) =>
        int.TryParse(text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out var port) ? port : null;

    private static string? Blank(string text) => string.IsNullOrWhiteSpace(text) ? null : text.Trim();
}
