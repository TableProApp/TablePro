using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// What to tell the user about how a connection opened.
public abstract record ConnectionWarning
{
    private ConnectionWarning()
    {
    }

    // A key was given for a file that isn't encrypted.
    public sealed record EncryptionKeyNotUsed : ConnectionWarning;

    // TLS was preferred, and the engine can't ask whether the server has it.
    public sealed record TlsNotUsed : ConnectionWarning;

    // Days is null where the server only says it's soon.
    public sealed record PasswordExpires(int? Days) : ConnectionWarning;
}

// Each catalog level is read when first asked for and shared by every caller.
public sealed partial class DatabaseSession : IAsyncDisposable
{
    private readonly Native.DatabaseSession _session;
    private readonly CredentialPrompterAdapter? _prompter;

    internal DatabaseSession(Native.DatabaseSession session, CredentialPrompterAdapter? prompter = null)
    {
        _session = session;
        _prompter = prompter;
        Id = Guid.Parse(session.Id());
        Name = session.Name();
        EngineId = session.DriverId();
    }

    public Guid Id { get; }

    public string Name { get; }

    public string EngineId { get; }

    public bool IsReadOnly => _session.ReadOnly();

    // The file the session opened, which a connection edited since may no longer name. Null for a server.
    public string? FilePath => _session.FilePath();

    // Whether the session opened with access to files outside its database, whatever was saved since.
    public bool AllowsFileAccess => _session.AllowsFileAccess();

    // Whether the engine reads SQL, so an IN list copied from its rows is something it runs.
    public bool SpeaksSql => _session.SpeaksSql();

    // What GateRun, StatementAt and the driver read a text with, so an editor splits and formats with it too. A reconnect
    // to another server may change it.
    public SqlGrammar Grammar => Mapping.Grammar(_session.Grammar());

    // OneDatabase while the session has no connection to ask.
    public DatabaseLayout Layout => Mapping.Layout(_session.DatabaseLayout());

    // The database the connection was asked to open; null for a file or a login that named none.
    public string? Database => _session.Database();

    // The current connection's server, which a reconnect reads again; null once the session is closed.
    public ServerIdentity? Server => _session.Server() is { } server ? Mapping.Server(server) : null;

    // Of the current connection; empty once the session is closed.
    public IReadOnlyList<ConnectionWarning> Warnings => Mapping.Warnings(_session.Warnings());

    internal Native.DatabaseSession Handle => _session;

    public async Task<IReadOnlyList<SchemaEntry>> GetSchemasAsync(CancellationToken cancellationToken = default)
    {
        var schemas = await CoreCall.RunAsync(token => _session.Schemas(token), cancellationToken)
            .ConfigureAwait(false);
        return [.. schemas.Select(Mapping.Schema)];
    }

    public async Task<IReadOnlyList<ObjectEntry>> GetObjectsAsync(
        ObjectScope scope,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(scope);
        var objects = await CoreCall.RunAsync(token => _session.Objects(Mapping.Scope(scope), token), cancellationToken)
            .ConfigureAwait(false);
        return [.. objects.Select(Mapping.Object)];
    }

    // For a change the catalog did not see, such as a new table.
    public async Task<IReadOnlyList<ObjectEntry>> RefreshObjectsAsync(
        ObjectScope scope,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(scope);
        var objects = await CoreCall.RunAsync(
                token => _session.RefreshObjects(Mapping.Scope(scope), token),
                cancellationToken)
            .ConfigureAwait(false);
        return [.. objects.Select(Mapping.Object)];
    }

    public async Task<IReadOnlyList<ColumnEntry>> GetColumnsAsync(
        TableName table,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var columns = await CoreCall.RunAsync(token => _session.Columns(Mapping.Table(table), token), cancellationToken)
            .ConfigureAwait(false);
        return [.. columns.Select(Mapping.Column)];
    }

    // What the filter bar offers on the table: the engine's operators per column, its combinators, raw SQL or not.
    public async Task<FilterChoices> GetFilterChoicesAsync(
        TableName table,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var choices = await CoreCall.RunAsync(
                token => _session.FilterChoices(Mapping.Table(table), token),
                cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Choices(choices);
    }

    // Returns once the read starts, so a bad filter throws here unsent; the token also stops the read, as Run's does.
    // Resume, from the page before, is where a server-paged table's next page starts; offset is read through otherwise.
    public async Task<TablePageRun> ReadTablePageAsync(
        TableName table,
        ColumnSort? sort,
        TableFilter? filter,
        long limit,
        long offset = 0,
        PageResume? resume = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentOutOfRangeException.ThrowIfNegative(limit);
        ArgumentOutOfRangeException.ThrowIfNegative(offset);
        var nativeFilter = filter is null ? null : Mapping.Filter(filter);
        var wake = new RunWake();
        var page = await CoreCall.RunAsync(
                token => _session.ReadTablePage(
                    Mapping.Table(table),
                    Mapping.Sort(sort),
                    nativeFilter,
                    checked((ulong)limit),
                    checked((ulong)offset),
                    resume?.Handle,
                    wake,
                    token),
                cancellationToken)
            .ConfigureAwait(false);
        return new TablePageRun(page, new QueryRun(page.Run(), wake, cancellationToken));
    }

    // Every row the filter selects, counted by the server.
    public async Task<long> CountRowsAsync(
        TableName table,
        TableFilter? filter = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var nativeFilter = filter is null ? null : Mapping.Filter(filter);
        var count = await CoreCall.RunAsync(
                token => _session.TableRowCount(Mapping.Table(table), nativeFilter, token),
                cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Count(count);
    }

    // The whole table's, from the engine's statistics, so it costs no count; null where the engine keeps none.
    public async Task<RowEstimate?> EstimateRowsAsync(TableName table, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var estimate = await CoreCall.RunAsync(
                token => _session.TableRowEstimate(Mapping.Table(table), token),
                cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Estimate(estimate);
    }

    // The row estimate with the table's comment and sizes, read in one metadata call.
    public async Task<TableInfo> GetTableInfoAsync(TableName table, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var info = await CoreCall.RunAsync(
                token => _session.TableInfo(Mapping.Table(table), token),
                cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Info(info);
    }

    // Kind decides whether a CREATE script belongs: a view gets none.
    public async Task<TableStructure> GetStructureAsync(
        TableName table,
        ObjectKind kind,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var structure = await CoreCall.RunAsync(
                token => _session.TableStructure(Mapping.Table(table), Mapping.Tag(kind), token),
                cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Structure(structure);
    }

    // Null when the object is gone or unreadable; a kind the engine keeps no text for throws driver.unsupported.
    public async Task<ObjectSource?> GetObjectDefinitionAsync(
        ObjectEntry entry,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(entry);
        var source = await CoreCall.RunAsync(
                token => _session.ObjectDefinition(Mapping.Entry(entry), token),
                cancellationToken)
            .ConfigureAwait(false);
        return source is null ? null : Mapping.Source(source);
    }

    public SessionHealth Health => Mapping.Health(_session.Health());

    // Waits until the health is no longer seen and returns it. Throws once the session is closed.
    public async Task<SessionHealth> WaitForHealthChangeAsync(
        SessionHealth seen,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(seen);
        var native = Mapping.Health(seen);
        var health = await CoreCall.RunAsync(token => _session.HealthChange(native, token), cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Health(health);
    }

    // Connects again now; the only way out of a failed health.
    public void Reconnect() => _session.Reconnect();

    // Null when a rerun could repeat a write or the engine cannot order by the column; ResultSet.SortedAsync then.
    public string? SortedQuery(string sql, IReadOnlyList<string> columns, int column, bool ascending)
    {
        ArgumentNullException.ThrowIfNull(sql);
        ArgumentNullException.ThrowIfNull(columns);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        return CoreCall.Run(() => _session.SortedQuery(sql, [.. columns], checked((uint)column), ascending));
    }

    // At the session's Safe Mode level now, read with the engine's own statement split.
    public RunGate GateRun(string sql)
    {
        ArgumentNullException.ThrowIfNull(sql);
        var gate = _session.GateRun(sql);
        return new RunGate(gate.Refused, [.. gate.Confirm], gate.Destructive);
    }

    // Whether running the text can change what the catalog lists; a COMMIT counts, since it may publish DDL run before it.
    public bool ChangesCatalog(string sql)
    {
        ArgumentNullException.ThrowIfNull(sql);
        return _session.ChangesCatalog(sql);
    }

    // The plans the connected server gives, in menu order. Empty for an engine without query-plan support.
    public IReadOnlyList<ExplainVariant> ExplainVariants() => [.. _session.ExplainVariants().Select(QueryPlans.Variant)];

    // A plan that runs the statement asks as the statement would; one that only plans it reads (core ADR 0095).
    public RunGate GateExplain(string statement, ExplainVariant variant)
    {
        ArgumentNullException.ThrowIfNull(statement);
        ArgumentNullException.ThrowIfNull(variant);
        var gate = _session.GateExplain(statement, variant.Id);
        return new RunGate(gate.Refused, [.. gate.Confirm], gate.Destructive);
    }

    // The batches Run All sends through QueryEditor.RunScript, each read by Safe Mode at the session's level now.
    public ScriptPlan PlanScript(string sql)
    {
        ArgumentNullException.ThrowIfNull(sql);
        return Mapping.ScriptPlan(_session.PlanScript(sql));
    }

    // The statement the caret is in, or the last one before it, split as GateRun and the driver split the text.
    public Range? StatementAt(string sql, int caret)
    {
        ArgumentNullException.ThrowIfNull(sql);
        ArgumentOutOfRangeException.ThrowIfNegative(caret);
        return _session.StatementAt(sql, checked((uint)caret)) is { } span
            ? new Range(checked((int)span.Start), checked((int)span.End))
            : null;
    }

    // What completes at caret for an editor in database, null for the connection's own. Null where nothing does, and
    // where nothing is typed yet in a place that takes anything unless asked. The catalog reads are the object tree's.
    // Where a statement can go it offers the built-in snippets and the keywords of savedQueries this connection shows.
    public async Task<SqlCompletion?> CompleteAsync(
        string text,
        int caret,
        bool asked,
        string? database = null,
        SavedQueries? savedQueries = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentOutOfRangeException.ThrowIfNegative(caret);
        ArgumentOutOfRangeException.ThrowIfGreaterThan(caret, text.Length);
        var store = savedQueries?.Store;
        var list = await CoreCall.RunAsync(
                token => _session.Complete(text, checked((uint)caret), asked, database, store, token),
                cancellationToken)
            .ConfigureAwait(false);
        return list is null ? null : new SqlCompletion(list);
    }

    // The level every run goes through now, Read only for a session that opened so.
    public SafeMode SafeMode => Mapping.Level(_session.SafeMode());

    // A level saved while the session is open applies to it at once. False when it crosses Read only, which only a
    // new connection can do; the session keeps its level until then.
    public bool SetSafeMode(SafeMode level) => _session.SetSafeMode(Mapping.Level(level));

    // A table's rows as a save sees them. Refresh reads the catalog again, as a tab's Refresh does.
    public async Task<TableEditor> OpenTableEditorAsync(
        TableName table,
        bool refresh,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var editor = await CoreCall.RunAsync(
                token => _session.TableEditor(Mapping.Table(table), refresh, token),
                cancellationToken)
            .ConfigureAwait(false);
        return new TableEditor(editor);
    }

    // A query result's rows as a save sees them; Lock says why not when the result is not one keyed table's rows.
    // Rows is the run's only set, read outside a transaction in the session's database, which the caller checks.
    public async Task<TableEditor> OpenResultEditorAsync(
        string sql,
        ResultSet rows,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(sql);
        ArgumentNullException.ThrowIfNull(rows);
        var editor = await CoreCall.RunAsync(
                token => _session.ResultEditor(sql, rows.Handle, token),
                cancellationToken)
            .ConfigureAwait(false);
        return new TableEditor(editor);
    }

    // The table's foreign keys and the other tables' keys that point at it, read in one operation.
    public async Task<TableKeys> ReadTableKeysAsync(TableName table, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        var keys = await CoreCall.RunAsync(token => _session.TableKeys(Mapping.Table(table), token), cancellationToken)
            .ConfigureAwait(false);
        return new TableKeys(keys);
    }

    // The rows the key on column can point at, for its picker. Null labels let the core choose a likely name.
    public async Task<ForeignKeyLookupResult> LookupForeignKeyAsync(
        TableKeys keys,
        string column,
        string searchTerm,
        IReadOnlyList<string>? labelColumns = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(keys);
        ArgumentNullException.ThrowIfNull(column);
        ArgumentNullException.ThrowIfNull(searchTerm);
        string[]? labels = labelColumns is null ? null : [.. labelColumns];
        var result = await CoreCall.RunAsync(
                token => _session.ForeignKeyLookup(keys.Handle, column, searchTerm, labels, token),
                cancellationToken)
            .ConfigureAwait(false);
        return Mapping.Lookup(result);
    }

    // An editor tab's own connection, which keeps its transaction from one run to the next.
    public Task<QueryEditor> OpenEditorAsync(CancellationToken cancellationToken = default) =>
        OpenEditorAsync(null, cancellationToken);

    // Opened in database, or moved there before it returns; one that cannot reach it is closed and the call throws.
    public async Task<QueryEditor> OpenEditorAsync(string? database, CancellationToken cancellationToken = default)
    {
        var editor = await CoreCall.RunAsync(token => _session.OpenEditor(database, token), cancellationToken)
            .ConfigureAwait(false);
        return new QueryEditor(editor);
    }

    // The server's databases the login sees: the connection's own marked default, the engine's own marked system.
    public async Task<IReadOnlyList<SchemaEntry>> GetDatabasesAsync(CancellationToken cancellationToken = default)
    {
        var databases = await CoreCall.RunAsync(token => _session.Databases(token), cancellationToken)
            .ConfigureAwait(false);
        return [.. databases.Select(Mapping.Schema)];
    }

    // A key-value engine's key; nothing is read until ReadMoreAsync.
    public KeyReader OpenKey(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return new KeyReader(_session.OpenKey(key));
    }

    public async ValueTask DisposeAsync()
    {
        _prompter?.Cancel();
        try
        {
            await CoreCall.RunAsync(() => _session.Close()).ConfigureAwait(false);
        }
        finally
        {
            _session.Dispose();
            _prompter?.Dispose();
        }
    }
}
