using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Generated types stay internal so a generator upgrade cannot change the API. Counts cross unsigned and fit a long.
internal static partial class Mapping
{
    public static CoreError Error(Native.ErrorInfo info) => new(
        info.Code,
        info.Codes,
        info.Message,
        info.Server is { } server
            ? new ServerMessage(
                server.Message,
                server.Code,
                server.Sqlstate,
                server.Detail,
                server.Hint,
                server.Position is { } position ? checked((int)position) : null)
            : null,
        info.Path,
        info.Secret is { } secret ? Kind(secret) : null,
        info.HostKey is { } key
            ? new HostKeyFailure(key.Host, key.Algorithm, key.Fingerprint, key.KnownHosts, key.Line, key.TrustAllowed)
            : null)
    {
        Redirect = info.Redirect is { } target
            ? target.Host.Contains(':') ? $"[{target.Host}]:{target.Port}" : $"{target.Host}:{target.Port}"
            : null,
        TlsFailure = info.TlsFailure is { } failure ? TlsFailureKind(failure) : null,
        Ai = info.Ai is { } ai ? Failure(ai) : null,
        Sync = Failure(info.Sync),
        StepUp = info.StepUp is { } challenge
            ? new StepUpChallenge(
                [.. challenge.AcrValues],
                challenge.MaxAgeSecs is { } age ? TimeSpan.FromSeconds(checked((long)age)) : null)
            : null,
        Terminal = info.Terminal is { } terminal ? TerminalFailure(terminal) : null,
        IoError = info.IoError is { } io ? FileIoErrorKind(io) : null,
    };

    private static FileIoError FileIoErrorKind(Native.FileIoErrorTag kind) => kind switch
    {
        Native.FileIoErrorTag.ResourceBusy => FileIoError.ResourceBusy,
        Native.FileIoErrorTag.StorageFull => FileIoError.StorageFull,
        _ => FileIoError.Other,
    };

    private static TlsFailure TlsFailureKind(Native.TlsFailureTag failure) => failure switch
    {
        Native.TlsFailureTag.UnknownIssuer => TlsFailure.UnknownIssuer,
        Native.TlsFailureTag.NameMismatch => TlsFailure.NameMismatch,
        Native.TlsFailureTag.Expired => TlsFailure.Expired,
        Native.TlsFailureTag.NotYetValid => TlsFailure.NotYetValid,
        Native.TlsFailureTag.Revoked => TlsFailure.Revoked,
        Native.TlsFailureTag.ServerRefusedTls => TlsFailure.ServerRefusedTls,
        Native.TlsFailureTag.ServerRequiresTls => TlsFailure.ServerRequiresTls,
        Native.TlsFailureTag.ServerRefusedStrict => TlsFailure.ServerRefusedStrict,
        Native.TlsFailureTag.ServerRequiresStrict => TlsFailure.ServerRequiresStrict,
        Native.TlsFailureTag.HandshakeRejected => TlsFailure.HandshakeRejected,
        Native.TlsFailureTag.CaFileInvalid => TlsFailure.CaFileInvalid,
        Native.TlsFailureTag.ClientIdentityInvalid => TlsFailure.ClientIdentityInvalid,
        _ => TlsFailure.Other,
    };

    public static DatabaseEngine Engine(Native.DriverInfo driver) => new(
        driver.Id,
        driver.DisplayName,
        driver.DataModel switch
        {
            Native.DataModelTag.KeyValue => DataModel.KeyValue,
            Native.DataModelTag.Document => DataModel.Document,
            _ => DataModel.Relational,
        },
        driver.Endpoint is Native.EndpointInfo.Network network ? network.DefaultPort : null,
        driver.Endpoint is Native.EndpointInfo.File file ? file.Suffixes : [],
        driver.Category switch
        {
            Native.EngineCategoryTag.Document => EngineCategory.Document,
            Native.EngineCategoryTag.KeyValue => EngineCategory.KeyValue,
            Native.EngineCategoryTag.Analytical => EngineCategory.Analytical,
            Native.EngineCategoryTag.WideColumn => EngineCategory.WideColumn,
            _ => EngineCategory.Relational,
        })
    {
        SupportedTlsModes = driver.SupportedTlsModes.Select(Tls).ToArray(),
        DefaultTlsMode = Tls(driver.DefaultTlsMode),
        TlsPorts = driver.TlsPorts.Select(port => (int)port).ToArray(),
        ServerNameOverride = driver.ServerNameOverride switch
        {
            Native.ServerNameOverrideTag.AnyRoute => ServerNameOverride.AnyRoute,
            Native.ServerNameOverrideTag.SshForwardOnly => ServerNameOverride.SshForwardOnly,
            _ => ServerNameOverride.Unsupported,
        },
        AuthModes = [.. driver.AuthModes.Select(Auth)],
        SupportsClientIdentity = driver.SupportsClientIdentity,
        OffersFileAccess = driver.OffersFileAccess,
        OpensEncryptedFiles = driver.Endpoint is Native.EndpointInfo.File { OpensEncryptedFiles: true },
        BacksUpToFile = driver.Endpoint is Native.EndpointInfo.File { BacksUpToFile: true },
        DatabaseRequired = driver.DatabaseRequired,
        OffersOracleLogin = driver.OffersOracleLogin,
    };

    public static IReadOnlyList<ConnectionWarning> Warnings(Native.ConnectionWarningTag[] warnings) =>
        [.. warnings.Select<Native.ConnectionWarningTag, ConnectionWarning>(warning => warning switch
        {
            Native.ConnectionWarningTag.EncryptionKeyNotUsed => new ConnectionWarning.EncryptionKeyNotUsed(),
            Native.ConnectionWarningTag.TlsNotUsed => new ConnectionWarning.TlsNotUsed(),
            Native.ConnectionWarningTag.PasswordExpires expires =>
                new ConnectionWarning.PasswordExpires(expires.Days is { } days ? checked((int)days) : null),
            _ => throw new ArgumentOutOfRangeException(nameof(warnings), warning, "A warning the core does not know."),
        })];

    public static SchemaEntry Schema(Native.SchemaEntry schema) =>
        new(schema.Name, schema.IsDefault, schema.IsSystem);

    public static DatabaseLayout Layout(Native.DatabaseLayoutTag layout) => layout switch
    {
        Native.DatabaseLayoutTag.AsSchemas => DatabaseLayout.AsSchemas,
        Native.DatabaseLayoutTag.WithSchemas => DatabaseLayout.WithSchemas,
        _ => DatabaseLayout.OneDatabase,
    };

    public static ObjectEntry Object(Native.ObjectEntry entry) =>
        new(entry.Schema, entry.Name, ObjectKind(entry.Kind), entry.ParentTable);

    public static Native.ObjectScopeArg Scope(ObjectScope scope) => scope switch
    {
        ObjectScope.NamedSchema named => new Native.ObjectScopeArg.Schema(named.Name),
        ObjectScope.AllSchemasScope => new Native.ObjectScopeArg.AllSchemas(),
        _ => new Native.ObjectScopeArg.DefaultSchema(),
    };

    public static Native.TableName Table(TableName table) => new(table.Schema, table.Name);

    public static Native.ColumnSort? Sort(ColumnSort? sort) =>
        sort is null ? null : new Native.ColumnSort(checked((uint)sort.Column), sort.Ascending);

    public static Native.TableFilterArg Filter(TableFilter filter) => new(
        filter.Combinator switch
        {
            FilterCombinator.Or => Native.CombinatorTag.Or,
            _ => Native.CombinatorTag.And,
        },
        [.. filter.Rules.Select(rule =>
            new Native.FilterRuleArg(rule.Column, Operator(rule.Operator), Value(rule.Value)))],
        filter.RawSql);

    private static Native.FilterValueArg? Value(FilterValue? value) => value switch
    {
        FilterValue.One single => new Native.FilterValueArg.Single(single.Value),
        FilterValue.Pair pair => new Native.FilterValueArg.Pair(pair.Low, pair.High),
        FilterValue.List list => new Native.FilterValueArg.List([.. list.Values]),
        _ => null,
    };

    private static Native.FilterOpTag Operator(FilterOperator op) => op switch
    {
        FilterOperator.Equal => Native.FilterOpTag.Eq,
        FilterOperator.NotEqual => Native.FilterOpTag.NotEq,
        FilterOperator.Less => Native.FilterOpTag.Lt,
        FilterOperator.LessOrEqual => Native.FilterOpTag.LtEq,
        FilterOperator.Greater => Native.FilterOpTag.Gt,
        FilterOperator.GreaterOrEqual => Native.FilterOpTag.GtEq,
        FilterOperator.Contains => Native.FilterOpTag.Contains,
        FilterOperator.StartsWith => Native.FilterOpTag.StartsWith,
        FilterOperator.EndsWith => Native.FilterOpTag.EndsWith,
        FilterOperator.Like => Native.FilterOpTag.Like,
        FilterOperator.NotLike => Native.FilterOpTag.NotLike,
        FilterOperator.ILike => Native.FilterOpTag.Ilike,
        FilterOperator.IsNull => Native.FilterOpTag.IsNull,
        FilterOperator.IsNotNull => Native.FilterOpTag.IsNotNull,
        FilterOperator.In => Native.FilterOpTag.In,
        FilterOperator.NotIn => Native.FilterOpTag.NotIn,
        FilterOperator.Between => Native.FilterOpTag.Between,
        _ => throw new ArgumentOutOfRangeException(nameof(op), op, "A filter operator the core does not know."),
    };

    private static FilterOperator Operator(Native.FilterOpTag op) => op switch
    {
        Native.FilterOpTag.Eq => FilterOperator.Equal,
        Native.FilterOpTag.NotEq => FilterOperator.NotEqual,
        Native.FilterOpTag.Lt => FilterOperator.Less,
        Native.FilterOpTag.LtEq => FilterOperator.LessOrEqual,
        Native.FilterOpTag.Gt => FilterOperator.Greater,
        Native.FilterOpTag.GtEq => FilterOperator.GreaterOrEqual,
        Native.FilterOpTag.Contains => FilterOperator.Contains,
        Native.FilterOpTag.StartsWith => FilterOperator.StartsWith,
        Native.FilterOpTag.EndsWith => FilterOperator.EndsWith,
        Native.FilterOpTag.Like => FilterOperator.Like,
        Native.FilterOpTag.NotLike => FilterOperator.NotLike,
        Native.FilterOpTag.Ilike => FilterOperator.ILike,
        Native.FilterOpTag.IsNull => FilterOperator.IsNull,
        Native.FilterOpTag.IsNotNull => FilterOperator.IsNotNull,
        Native.FilterOpTag.In => FilterOperator.In,
        Native.FilterOpTag.NotIn => FilterOperator.NotIn,
        Native.FilterOpTag.Between => FilterOperator.Between,
        _ => throw new InvalidOperationException($"The core sent a filter operator this build does not know: {op}"),
    };

    public static FilterChoices Choices(Native.FilterChoices choices) => new(
        [.. choices.Columns.Select(column =>
            new FilterColumn(column.Name, [.. column.Operators.Select(op => Operator(op))]))],
        [.. choices.Combinators.Select(combinator => combinator switch
        {
            Native.CombinatorTag.Or => FilterCombinator.Or,
            _ => FilterCombinator.And,
        })],
        choices.AcceptsRawSql);

    public static TableStructure Structure(Native.TableStructure structure) => new(
        [.. structure.Columns.Select(column => new StructureColumn(
            column.Name,
            column.TypeName,
            column.Nullable,
            column.DefaultValue,
            column.PrimaryKey,
            column.AutoIncrement,
            column.Generated,
            column.Comment))],
        [.. structure.Indexes.Select(index =>
            new StructureIndex(index.Name, index.Keys, index.Unique, index.Primary, index.Predicate))],
        [.. structure.ForeignKeys.Select(key => new StructureForeignKey(
            key.Name,
            key.Columns,
            key.RefSchema,
            key.RefTable,
            key.RefColumns,
            key.OnDelete,
            key.OnUpdate))],
        structure.Ddl,
        [.. structure.Unseen.Select(part => new UnseenPart(
            part.Kind switch
            {
                Native.UnseenPartTag.ColumnDefault => UnseenPartKind.ColumnDefault,
                Native.UnseenPartTag.ComputedColumn => UnseenPartKind.ComputedColumn,
                Native.UnseenPartTag.IndexFilter => UnseenPartKind.IndexFilter,
                _ => UnseenPartKind.ForeignKey,
            },
            part.Name))]);

    // Null where the engine keeps no statistics for the table, as SQLite before ANALYZE.
    public static RowEstimate? Estimate(Native.RowEstimate estimate) => estimate switch
    {
        Native.RowEstimate.Exact exact => new RowEstimate(Count(exact.Rows), IsExact: true),
        Native.RowEstimate.Approximate approximate => new RowEstimate(Count(approximate.Rows), IsExact: false),
        _ => null,
    };

    public static TableInfo Info(Native.TableInfoRecord info) => new(
        Estimate(info.Rows),
        info.Comment,
        info.DataBytes is { } data ? Count(data) : null,
        info.IndexBytes is { } index ? Count(index) : null,
        info.TotalBytes is { } total ? Count(total) : null);

    public static ServerIdentity Server(Native.ServerIdentity server) => new(
        server.Product,
        server.Version,
        server.Report,
        server.Kind == Native.ServerKind.Library ? ServerKind.Library : ServerKind.Server);

    public static ObjectSource Source(Native.ObjectSource source) =>
        new(source.Sql, source.Database, source.OpensInEditor);

    public static Native.ObjectEntry Entry(ObjectEntry entry) =>
        new(entry.Schema, entry.Name, Tag(entry.Kind), entry.ParentTable);

    public static Native.ObjectKindTag Tag(ObjectKind kind) => kind switch
    {
        Interop.ObjectKind.Table => Native.ObjectKindTag.Table,
        Interop.ObjectKind.PartitionedTable => Native.ObjectKindTag.PartitionedTable,
        Interop.ObjectKind.View => Native.ObjectKindTag.View,
        Interop.ObjectKind.MaterializedView => Native.ObjectKindTag.MaterializedView,
        Interop.ObjectKind.ForeignTable => Native.ObjectKindTag.ForeignTable,
        Interop.ObjectKind.Sequence => Native.ObjectKindTag.Sequence,
        Interop.ObjectKind.Function => Native.ObjectKindTag.Function,
        Interop.ObjectKind.Procedure => Native.ObjectKindTag.Procedure,
        Interop.ObjectKind.Trigger => Native.ObjectKindTag.Trigger,
        Interop.ObjectKind.Dictionary => Native.ObjectKindTag.Dictionary,
        Interop.ObjectKind.Key => Native.ObjectKindTag.Key,
        _ => Native.ObjectKindTag.Other,
    };

    public static ColumnEntry Column(Native.ColumnEntry column) => new(
        column.Name,
        column.TypeName,
        Kind(column.ValueKind),
        column.Nullable,
        column.PrimaryKey,
        column.AutoIncrement,
        column.Generated,
        column.Comment);

    public static ResultColumn ResultColumn(Native.ResultColumnInfo column) =>
        new(column.Name, column.TypeName, Kind(column.ValueKind));

    public static Native.RunSettings Settings(QueryOptions options) => new(
        options.RowLimit is { } limit ? checked((ulong)limit) : null,
        options.Timeout is { } timeout ? checked((ulong)timeout.TotalMilliseconds) : null,
        options.ByteLimit is { } bytes ? checked((ulong)bytes) : null);

    public static QueryEvent Event(Native.RunEvent nativeEvent) => nativeEvent switch
    {
        Native.RunEvent.ResultSetStarted started =>
            new QueryEvent.ResultSetStarted(Index(started.SetIndex), Columns(started.Columns)),
        Native.RunEvent.ColumnsResolved resolved =>
            new QueryEvent.ColumnsResolved(Index(resolved.SetIndex), Columns(resolved.Columns)),
        Native.RunEvent.RowsAppended rows => new QueryEvent.RowsAppended(Index(rows.SetIndex), Count(rows.RowCount)),
        Native.RunEvent.RowLimitReached limit =>
            new QueryEvent.RowLimitReached(Index(limit.SetIndex), Count(limit.Retained)),
        Native.RunEvent.ByteLimitReached bytes => new QueryEvent.ByteLimitReached(
            Index(bytes.SetIndex),
            Count(bytes.Retained),
            Count(bytes.LimitBytes)),
        Native.RunEvent.ResultSetFinished finished => new QueryEvent.ResultSetFinished(
            Index(finished.SetIndex),
            Count(finished.RowCount),
            finished.TotalRows is { } total ? Count(total) : null,
            TruncationOf(finished.Truncation)),
        Native.RunEvent.CommandCompleted command =>
            new QueryEvent.CommandCompleted(command.RowsAffected is { } affected ? Count(affected) : null),
        Native.RunEvent.Notice notice => new QueryEvent.Notice(notice.Severity, notice.Message, notice.Code),
        Native.RunEvent.NoticeLimitReached limit => new QueryEvent.NoticeLimitReached(Count(limit.Retained)),
        Native.RunEvent.Finished finished =>
            new QueryEvent.Finished(Outcome(finished.Outcome), Transaction(finished.Transaction)),
        _ => throw new InvalidOperationException($"The core sent an event this build does not know: {nativeEvent}"),
    };

    private static Truncation TruncationOf(Native.TruncationTag truncation) => truncation switch
    {
        Native.TruncationTag.Complete => Truncation.Complete,
        Native.TruncationTag.ServerStopped => Truncation.ServerStopped,
        Native.TruncationTag.ReadPastLimit => Truncation.ReadPastLimit,
        Native.TruncationTag.ByteLimit => Truncation.ByteLimit,
        _ => throw new InvalidOperationException($"The core sent a truncation this build does not know: {truncation}"),
    };

    public static QueryOutcome Outcome(Native.RunOutcome outcome) => outcome switch
    {
        Native.RunOutcome.Completed completed =>
            new QueryOutcome.Completed(TimeSpan.FromMilliseconds(completed.ElapsedMs)),
        Native.RunOutcome.Failed failed => new QueryOutcome.Failed(Error(failed.Info)),
        Native.RunOutcome.TimedOut timedOut => new QueryOutcome.TimedOut(timedOut.ServerCancelled),
        _ => new QueryOutcome.Cancelled(),
    };

    public static TransactionState Transaction(Native.TransactionStateTag state) => state switch
    {
        Native.TransactionStateTag.Idle => TransactionState.Idle,
        Native.TransactionStateTag.InTransaction => TransactionState.InTransaction,
        Native.TransactionStateTag.Failed => TransactionState.Failed,
        _ => TransactionState.Unknown,
    };

    public static SessionHealth Health(Native.SessionHealthTag health) => health switch
    {
        Native.SessionHealthTag.Reconnecting reconnecting =>
            new SessionHealth.Reconnecting(checked((int)reconnecting.Attempt)),
        Native.SessionHealthTag.Offline => new SessionHealth.Offline(),
        Native.SessionHealthTag.Failed failed => new SessionHealth.Failed(
            failed.Cause switch
            {
                Native.FailureCauseTag.Tls => FailureCause.Tls,
                Native.FailureCauseTag.Configuration => FailureCause.Configuration,
                Native.FailureCauseTag.HostKey => FailureCause.HostKey,
                _ => FailureCause.Authentication,
            },
            failed.Reason is { } reason ? Error(reason) : null),
        _ => new SessionHealth.Online(),
    };

    public static Native.SessionHealthTag Health(SessionHealth health) => health switch
    {
        SessionHealth.Reconnecting reconnecting =>
            new Native.SessionHealthTag.Reconnecting(checked((uint)reconnecting.Attempt)),
        SessionHealth.Offline => new Native.SessionHealthTag.Offline(),
        SessionHealth.Failed failed => new Native.SessionHealthTag.Failed(
            failed.Cause switch
            {
                FailureCause.Tls => Native.FailureCauseTag.Tls,
                FailureCause.Configuration => Native.FailureCauseTag.Configuration,
                FailureCause.HostKey => Native.FailureCauseTag.HostKey,
                _ => Native.FailureCauseTag.Authentication,
            },
            failed.Reason is { } reason ? Error(reason) : null),
        _ => new Native.SessionHealthTag.Online(),
    };

    public static SecretKind Kind(Native.SecretKindTag kind) => kind switch
    {
        Native.SecretKindTag.SshPassword => SecretKind.SshPassword,
        Native.SecretKindTag.SshPassphrase => SecretKind.SshPassphrase,
        _ => SecretKind.DatabasePassword,
    };

    public static Native.SecretKindTag Kind(SecretKind kind) => kind switch
    {
        SecretKind.SshPassword => Native.SecretKindTag.SshPassword,
        SecretKind.SshPassphrase => Native.SecretKindTag.SshPassphrase,
        _ => Native.SecretKindTag.DatabasePassword,
    };

    public static ProfileKind Profile(Native.ProfileKindTag kind) => kind switch
    {
        Native.ProfileKindTag.Credential => ProfileKind.Credential,
        _ => ProfileKind.Ssh,
    };

    public static Native.SecretDeletionTag Deletion(SecretDeletion deletion) => deletion switch
    {
        SecretDeletion.NotOwned => Native.SecretDeletionTag.NotOwned,
        _ => Native.SecretDeletionTag.Deleted,
    };

    // A health the app hands back to wait on compares by its fields, and the reason never differs.
    private static Native.ErrorInfo Error(CoreError error) => new(
        error.Code,
        [.. error.Codes],
        error.Message,
        error.Server is { } server
            ? new Native.ServerMessage(
                server.Message,
                server.Code,
                server.SqlState,
                server.Detail,
                server.Hint,
                server.Position is { } position ? checked((uint)position) : null)
            : null,
        error.Path,
        error.Secret is { } secret ? Kind(secret) : null,
        error.HostKey is { } key
            ? new Native.HostKeyFailure(key.Host, key.Algorithm, key.Fingerprint, key.KnownHosts, key.Line, key.TrustAllowed)
            : null,
        error.TlsFailure is { } failure ? TlsFailureKind(failure) : null);

    private static Native.TlsFailureTag TlsFailureKind(TlsFailure failure) => failure switch
    {
        TlsFailure.UnknownIssuer => Native.TlsFailureTag.UnknownIssuer,
        TlsFailure.NameMismatch => Native.TlsFailureTag.NameMismatch,
        TlsFailure.Expired => Native.TlsFailureTag.Expired,
        TlsFailure.NotYetValid => Native.TlsFailureTag.NotYetValid,
        TlsFailure.Revoked => Native.TlsFailureTag.Revoked,
        TlsFailure.ServerRefusedTls => Native.TlsFailureTag.ServerRefusedTls,
        TlsFailure.ServerRequiresTls => Native.TlsFailureTag.ServerRequiresTls,
        TlsFailure.ServerRefusedStrict => Native.TlsFailureTag.ServerRefusedStrict,
        TlsFailure.ServerRequiresStrict => Native.TlsFailureTag.ServerRequiresStrict,
        TlsFailure.HandshakeRejected => Native.TlsFailureTag.HandshakeRejected,
        TlsFailure.CaFileInvalid => Native.TlsFailureTag.CaFileInvalid,
        TlsFailure.ClientIdentityInvalid => Native.TlsFailureTag.ClientIdentityInvalid,
        _ => Native.TlsFailureTag.Other,
    };

    // Every tag named: a tag this build does not know must not land in another item's slot.
    public static SecretItem Item(Native.SecretItemTag item) => item switch
    {
        Native.SecretItemTag.McpToken => SecretItem.McpToken,
        Native.SecretItemTag.AnthropicKey => SecretItem.AnthropicKey,
        Native.SecretItemTag.OpenAiKey => SecretItem.OpenAIKey,
        Native.SecretItemTag.OpenAiCompatibleKey => SecretItem.OpenAICompatibleKey,
        Native.SecretItemTag.AccountRefreshToken => SecretItem.AccountRefreshToken,
        Native.SecretItemTag.AccountRefreshTokenFor keyed => SecretItem.AccountRefreshTokenFor(keyed.SignInKey),
        _ => throw new ArgumentOutOfRangeException(nameof(item), item, "A secret item the core added after this build."),
    };

    public static Native.HostConfig Host(HostConfiguration configuration) =>
        new(configuration.ClientVersion, configuration.StorageDirectory);

    public static Native.WindowsInstallTag Install(WindowsInstall install) => install switch
    {
        WindowsInstall.Store => new Native.WindowsInstallTag.Store(),
        WindowsInstall.Other other => new Native.WindowsInstallTag.Other(other.Scope),
        _ => throw new ArgumentOutOfRangeException(nameof(install), install, null),
    };

    public static Native.ConnectionSecrets Secrets(ConnectionSecrets secrets) =>
        new(secrets.DatabasePassword, secrets.SshPassword, secrets.SshPassphrase);

    public static Native.SafeModeTag Level(SafeMode level) => level switch
    {
        SafeMode.ConfirmWrites => Native.SafeModeTag.Alert,
        SafeMode.ReadOnly => Native.SafeModeTag.ReadOnly,
        _ => Native.SafeModeTag.Silent,
    };

    // The level a session here runs for a stored one, rounded up by the core; a save of it keeps the stored level.
    public static SafeMode Level(Native.SafeModeTag level) => Native.CoreMethods.SafeModeEnforced(level) switch
    {
        Native.SafeModeTag.Silent => SafeMode.Off,
        Native.SafeModeTag.Alert => SafeMode.ConfirmWrites,
        _ => SafeMode.ReadOnly,
    };

    public static Native.AuthModeTag Auth(AuthMode mode) => mode switch
    {
        AuthMode.Integrated => Native.AuthModeTag.Integrated,
        AuthMode.EntraToken => Native.AuthModeTag.EntraToken,
        _ => Native.AuthModeTag.Password,
    };

    public static AuthMode Auth(Native.AuthModeTag mode) => mode switch
    {
        Native.AuthModeTag.Integrated => AuthMode.Integrated,
        Native.AuthModeTag.EntraToken => AuthMode.EntraToken,
        _ => AuthMode.Password,
    };

    public static Native.ConnectionRecord Record(SavedConnection connection) => new(
        connection.Id?.ToString() ?? string.Empty,
        connection.Name,
        connection.EngineId,
        connection.Host,
        checked((ushort)connection.Port),
        connection.Database,
        connection.UserName,
        Auth(connection.AuthMode),
        new Native.TlsSettings(
            Tls(connection.Tls.Mode),
            connection.Tls.CaFile,
            connection.Tls.ClientCertificate,
            connection.Tls.ClientKey,
            connection.Tls.ServerName),
        connection.Ssh is { } ssh
            ? new Native.SshSettings(
                ssh.Host,
                ssh.Port is { } port ? checked((ushort)port) : null,
                ssh.UserName,
                [.. ssh.JumpHosts.SelectMany(Native.CoreMethods.ParseJumpHosts)],
                ssh.Auth switch
                {
                    SshAuthMethod.PrivateKey => new Native.SshAuthTag.PrivateKey(ssh.KeyPath, ssh.KeyHasPassphrase),
                    SshAuthMethod.Password => new Native.SshAuthTag.Password(),
                    SshAuthMethod.KeyboardInteractive => new Native.SshAuthTag.KeyboardInteractive(),
                    _ => new Native.SshAuthTag.Agent(),
                })
            : null,
        Level(connection.SafeMode),
        connection.QueryTimeoutSeconds is { } timeout ? checked((uint)timeout) : null,
        connection.Color,
        connection.GroupId?.ToString(),
        connection.LastOpened?.ToUnixTimeMilliseconds(),
        [.. connection.Tags.Select(tag => tag.ToString())],
        connection.AiPolicy is { } policy ? Policy(policy) : null,
        connection.ExternalAccess is { } access ? Access(access) : null,
        connection.ProjectId?.ToString(),
        LocalOnly: connection.LocalOnly,
        ConnectTimeoutSecs: connection.ConnectTimeoutSeconds is { } connect ? checked((uint)connect) : null,
        AllowsFileAccess: connection.AllowsFileAccess,
        EditedFrom: connection.EditedFrom,
        Oracle: connection.Oracle is { } oracle
            ? new Native.OracleLoginRecord(
                oracle.NamesSid,
                oracle.Role switch
                {
                    OracleRole.SysDba => Native.OracleRoleTag.SysDba,
                    OracleRole.SysOper => Native.OracleRoleTag.SysOper,
                    _ => Native.OracleRoleTag.Normal,
                },
                oracle.Encryption switch
                {
                    OracleEncryption.Requested => Native.OracleEncryptionTag.Requested,
                    OracleEncryption.Required => Native.OracleEncryptionTag.Required,
                    OracleEncryption.Rejected => Native.OracleEncryptionTag.Rejected,
                    _ => Native.OracleEncryptionTag.Accepted,
                })
            : null,
        RecordedType: connection.RecordedType);

    public static SavedConnection Connection(Native.ConnectionRecord record) => new(
        Guid.Parse(record.Id),
        record.Name,
        record.DriverId,
        record.Host,
        record.Port,
        record.Database,
        record.Username,
        new TlsSettings(
            Tls(record.Tls.Mode),
            record.Tls.CaFile,
            record.Tls.ClientCertificate,
            record.Tls.ClientKey,
            record.Tls.ServerName),
        Level(record.SafeMode),
        Auth(record.AuthMode),
        // A tunnel switched off reads as none; the core keeps its settings, and a save without one keeps them off.
        record.Ssh is { Enabled: not false } ssh
            ? new SshSettings(
                ssh.Host,
                ssh.Port,
                ssh.Username,
                [.. ssh.JumpHosts.Select(hop => Native.CoreMethods.JumpHostsText([hop]))],
                ssh.Auth switch
                {
                    Native.SshAuthTag.PrivateKey => SshAuthMethod.PrivateKey,
                    Native.SshAuthTag.Password => SshAuthMethod.Password,
                    Native.SshAuthTag.KeyboardInteractive => SshAuthMethod.KeyboardInteractive,
                    _ => SshAuthMethod.Agent,
                },
                ssh.Auth is Native.SshAuthTag.PrivateKey key ? key.Path : null,
                ssh.Auth is Native.SshAuthTag.PrivateKey { HasPassphrase: true })
            : null,
        record.QueryTimeoutSecs is { } seconds ? checked((int)seconds) : null,
        record.Color,
        record.GroupId is { } group ? Guid.Parse(group) : null,
        record.LastOpenedMs is { } opened ? DateTimeOffset.FromUnixTimeMilliseconds(opened) : null)
    {
        Tags = [.. record.Tags.Select(Guid.Parse)],
        AiPolicy = Policy(record.AiPolicy ?? Native.AiPolicyTag.Ask),
        ExternalAccess = Access(record.ExternalAccess ?? Native.ExternalAccessTag.ReadOnly),
        ProjectId = record.ProjectId is { } project ? Guid.Parse(project) : null,
        ConnectTimeoutSeconds = record.ConnectTimeoutSecs is { } connect ? checked((int)connect) : null,
        AllowsFileAccess = record.AllowsFileAccess,
        Oracle = record.Oracle is { } oracle
            ? new OracleLogin(
                oracle.NamesSid,
                oracle.Role switch
                {
                    Native.OracleRoleTag.SysDba => OracleRole.SysDba,
                    Native.OracleRoleTag.SysOper => OracleRole.SysOper,
                    _ => OracleRole.Normal,
                },
                oracle.Encryption switch
                {
                    Native.OracleEncryptionTag.Requested => OracleEncryption.Requested,
                    Native.OracleEncryptionTag.Required => OracleEncryption.Required,
                    Native.OracleEncryptionTag.Rejected => OracleEncryption.Rejected,
                    _ => OracleEncryption.Accepted,
                })
            : null,
        RecordedType = record.RecordedType,
    };

    public static ConnectionGroup Group(Native.GroupRecord group) => new(
        Guid.Parse(group.Id),
        group.Name,
        group.ParentId is { } parent ? Guid.Parse(parent) : null,
        checked((int)group.Order),
        group.Color)
    {
        ProjectId = group.ProjectId is { } project ? Guid.Parse(project) : null,
    };

    public static ConnectionProject Project(Native.ProjectRecord project) => new(
        Guid.Parse(project.Id),
        project.Name,
        checked((int)project.Order),
        project.Color);

    public static LibrarySnapshot Snapshot(Native.LibrarySnapshot snapshot)
    {
        var kept = snapshot.LocalOnly.ToHashSet(StringComparer.OrdinalIgnoreCase);
        return new(
            [.. snapshot.Connections.Select(each => Connection(each) with { LocalOnly = kept.Contains(each.Id) })],
            [.. snapshot.Groups.Select(Group)],
            [.. snapshot.Favorites.Select(Guid.Parse)],
            [.. snapshot.Recent.Select(Guid.Parse)])
        {
            Tags = [.. snapshot.Tags.Select(tag => new ConnectionTag(Guid.Parse(tag.Id), tag.Name, tag.Color))],
            Projects = [.. snapshot.Projects.Select(Project)],
            Scope = snapshot.Scope is { } scope ? Guid.Parse(scope) : null,
        };
    }

    public static ParsedConnectionUrl Url(Native.ParsedConnectionUrl url) => new(
        url.DriverId,
        url.Host,
        url.Port,
        url.Username,
        url.Password,
        url.Database,
        url.TlsMode is { } mode ? Tls(mode) : null,
        url.CaFile,
        url.ClientCertificate,
        url.ClientKey,
        url.ServerName);

    private static Native.TlsModeTag Tls(TlsMode mode) => mode switch
    {
        TlsMode.Disable => Native.TlsModeTag.Disable,
        TlsMode.Prefer => Native.TlsModeTag.Prefer,
        TlsMode.Require => Native.TlsModeTag.Require,
        TlsMode.VerifyCa => Native.TlsModeTag.VerifyCa,
        TlsMode.Strict => Native.TlsModeTag.Strict,
        _ => Native.TlsModeTag.VerifyFull,
    };

    public static TlsMode Tls(Native.TlsModeTag mode) => mode switch
    {
        Native.TlsModeTag.Disable => TlsMode.Disable,
        Native.TlsModeTag.Prefer => TlsMode.Prefer,
        Native.TlsModeTag.Require => TlsMode.Require,
        Native.TlsModeTag.VerifyCa => TlsMode.VerifyCa,
        Native.TlsModeTag.Strict => TlsMode.Strict,
        _ => TlsMode.VerifyFull,
    };

    // The generated enum carries the core's own byte values.
    public static ValueKind Kind(Native.ValueKind kind) => (ValueKind)(byte)kind;

    public static long Count(ulong count) => checked((long)count);

    private static int Index(uint index) => checked((int)index);

    private static List<ResultColumn> Columns(Native.ResultColumnInfo[] columns) =>
        [.. columns.Select(ResultColumn)];

    private static ObjectKind ObjectKind(Native.ObjectKindTag kind) => kind switch
    {
        Native.ObjectKindTag.Table => Interop.ObjectKind.Table,
        Native.ObjectKindTag.PartitionedTable => Interop.ObjectKind.PartitionedTable,
        Native.ObjectKindTag.View => Interop.ObjectKind.View,
        Native.ObjectKindTag.MaterializedView => Interop.ObjectKind.MaterializedView,
        Native.ObjectKindTag.ForeignTable => Interop.ObjectKind.ForeignTable,
        Native.ObjectKindTag.Sequence => Interop.ObjectKind.Sequence,
        Native.ObjectKindTag.Function => Interop.ObjectKind.Function,
        Native.ObjectKindTag.Procedure => Interop.ObjectKind.Procedure,
        Native.ObjectKindTag.Trigger => Interop.ObjectKind.Trigger,
        Native.ObjectKindTag.Dictionary => Interop.ObjectKind.Dictionary,
        Native.ObjectKindTag.Key => Interop.ObjectKind.Key,
        _ => Interop.ObjectKind.Other,
    };

    // The kinds a maintenance operation acts on, as the object tree names them.
    public static ObjectKind Kind(Native.ObjectKindTag kind) => ObjectKind(kind);

    public static Native.CellEdit Edit(CellEdit edit) => edit switch
    {
        CellEdit.Text text => new Native.CellEdit.Text(text.Value),
        CellEdit.Float number => new Native.CellEdit.Float(number.Value),
        CellEdit.Stored stored => new Native.CellEdit.Stored(stored.Value, Storage(stored.Storage)),
        CellEdit.Toggle flag => new Native.CellEdit.Toggle(flag.Value),
        CellEdit.Bytes binary => new Native.CellEdit.Bytes(binary.Value.ToArray()),
        CellEdit.Null => new Native.CellEdit.Null(),
        _ => new Native.CellEdit.Default(),
    };

    public static CellEdit Edit(Native.CellEdit edit) => edit switch
    {
        Native.CellEdit.Text text => new CellEdit.Text(text.TextValue),
        Native.CellEdit.Float number => new CellEdit.Float(number.Value),
        Native.CellEdit.Stored stored => new CellEdit.Stored(stored.Value, Storage(stored.Storage)),
        Native.CellEdit.Toggle flag => new CellEdit.Toggle(flag.Value),
        Native.CellEdit.Bytes binary => new CellEdit.Bytes(binary.BytesValue),
        Native.CellEdit.Null => CellEdit.Null.Instance,
        _ => CellEdit.ServerDefault.Instance,
    };

    public static StorageClass Storage(Native.StorageClass storage) => storage switch
    {
        Native.StorageClass.Integer => StorageClass.Integer,
        Native.StorageClass.Real => StorageClass.Real,
        Native.StorageClass.Text => StorageClass.Text,
        _ => StorageClass.Declared,
    };

    public static Native.StorageClass Storage(StorageClass storage) => storage switch
    {
        StorageClass.Integer => Native.StorageClass.Integer,
        StorageClass.Real => Native.StorageClass.Real,
        StorageClass.Text => Native.StorageClass.Text,
        _ => Native.StorageClass.Declared,
    };

    public static EditLock Lock(Native.EditLock locked) => locked switch
    {
        Native.EditLock.ReadOnlyConnection => EditLock.ReadOnlyConnection,
        Native.EditLock.NoPrimaryKey => EditLock.NoPrimaryKey,
        Native.EditLock.KeyUnreadable => EditLock.KeyUnreadable,
        Native.EditLock.NotOneSelect => EditLock.NotOneSelect,
        Native.EditLock.MoreThanOneTable => EditLock.MoreThanOneTable,
        Native.EditLock.Collapsed => EditLock.Collapsed,
        Native.EditLock.Untraced => EditLock.Untraced,
        Native.EditLock.KeyNotShown => EditLock.KeyNotShown,
        _ => EditLock.ColumnsChanged,
    };

    public static SaveGate Gate(Native.SaveGate gate) => gate switch
    {
        Native.SaveGate.Run => SaveGate.Run,
        Native.SaveGate.Confirm => SaveGate.Confirm,
        _ => SaveGate.Refuse,
    };
}
