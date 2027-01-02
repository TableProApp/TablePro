using TablePro.Interop;

namespace TablePro.App.Model;

// What a tab uses of its connection's session, with the one hold on it that the tab's close lets go.
public interface ITabSession
{
    string Name { get; }

    string EngineId { get; }

    bool IsReadOnly { get; }

    // Whether the engine reads SQL, so an IN list copied from its rows is something it runs.
    bool SpeaksSql { get; }

    // How the server's databases stand to the catalog; OneDatabase where a connection reaches one.
    DatabaseLayout Layout { get; }

    // The database the connection was asked to open; null for a file or a login that named none.
    string? Database { get; }

    // The current connection's server, which a reconnect reads again; null once the session is closed.
    ServerIdentity? Server { get; }

    // Opened in database, or moved there before it returns; one that cannot reach it is closed and the call throws.
    Task<ITabEditor> OpenEditorAsync(string? database, CancellationToken cancellationToken);

    // The server's databases the login sees, the connection's own marked default and the engine's own system.
    Task<IReadOnlyList<SchemaEntry>> GetDatabasesAsync(CancellationToken cancellationToken);

    // Starts the page's read on a pooled connection and returns at once; the token stops the read as well. Continuation
    // is where a server-paged table's next page starts, from the page before; offset is read through otherwise.
    Task<TablePageRead> ReadTablePageAsync(
        TableName table,
        ColumnSort? sort,
        TableFilter? filter,
        long limit,
        long offset,
        IPageResume? continuation,
        CancellationToken cancellationToken);

    Task<long> CountRowsAsync(TableName table, TableFilter? filter, CancellationToken cancellationToken);

    // The whole table's, from the engine's statistics; null where the engine keeps none.
    Task<RowEstimate?> EstimateRowsAsync(TableName table, CancellationToken cancellationToken);

    Task<FilterChoices> GetFilterChoicesAsync(TableName table, CancellationToken cancellationToken);

    Task<TableStructure> GetStructureAsync(TableName table, ObjectKind kind, CancellationToken cancellationToken);

    // The row estimate with the table's comment and sizes, each null where the engine keeps none.
    Task<TableInfo> GetTableInfoAsync(TableName table, CancellationToken cancellationToken);

    // Null when the object is gone or the engine cannot read its definition.
    Task<ObjectSource?> GetObjectDefinitionAsync(ObjectEntry entry, CancellationToken cancellationToken);

    // The schema's tables and keys, the connection's default schema when null; the token stops the reads on the server.
    Task<SchemaDiagram> ReadDiagramAsync(
        string? schema,
        IProgress<DiagramReadProgress>? progress,
        CancellationToken cancellationToken);

    RunGate GateRun(string sql);

    // Whether running the text can change what the sidebar lists. A COMMIT counts.
    bool ChangesCatalog(string sql);

    // The batches Run All sends, each read by Safe Mode on its own; offsets count in sql.
    ScriptPlan PlanScript(string sql);

    Range? StatementAt(string sql, int caret);

    string? SortedQuery(string sql, IReadOnlyList<string> columns, int column, bool ascending);

    // Refresh reads the table's columns from the server again, as a Refresh of the tab asks.
    Task<ITableEditor> OpenTableEditorAsync(TableName table, bool refresh, CancellationToken cancellationToken);

    // Lock says why not when the rows are not one keyed table's; `rows` is the run's only set, null when none shows.
    Task<ITableEditor> OpenResultEditorAsync(string sql, ResultSet? rows, CancellationToken cancellationToken);

    Task<ITableKeys> ReadTableKeysAsync(TableName table, CancellationToken cancellationToken);

    Task<ForeignKeyLookupResult> LookupForeignKeyAsync(
        ITableKeys keys,
        string column,
        string searchTerm,
        IReadOnlyList<string>? labelColumns,
        CancellationToken cancellationToken);

    // One column's values of rows a result holds as an IN list in the engine's spelling, for rows no editor holds.
    GridCopy CopyInClause(ResultSet rows, IReadOnlyList<long> places, int column);

    // The table as the server defines it now; null opens a new table in schema, the connection's default when null.
    Task<ITableDesigner> OpenTableDesignerAsync(TableName? table, string? schema, CancellationToken cancellationToken);

    // The catalog's objects in scope as the object tree reads them, for a foreign key's table to pick from.
    Task<IReadOnlyList<ObjectEntry>> GetObjectsAsync(ObjectScope scope, CancellationToken cancellationToken);

    ValueTask ReleaseAsync();
}

// The run gives the page's rows as an editor run's events do; columns past VisibleColumns are the row's address.
// Without CanSeek an offset reads through the rows before it; NextPage, once the run finished, resumes after it.
public sealed record TablePageRead(
    ITabRun Run,
    int VisibleColumns,
    bool CanSeek,
    string? ViewSql = null,
    Func<IPageResume?>? NextPage = null);

// Where a server-paged table's next page starts; only a read of the same table, sort, filter and size takes it.
public interface IPageResume : IDisposable;

// A table's or a query result's rows as the save sees them, keyed by the primary key (ADR 0068). The editor holds the
// pending edits and undo; the app records edits by place and reads the overlay by place. `rows` is the set shown, null
// when none is.
public interface ITableEditor : IDisposable
{
    // The connection's and the table's lock, read again on each call: a level saved while connected can make it read only.
    EditLock? Lock { get; }

    // What else locks one page's rows, as a key that cannot be read back exactly; asked once the page is read.
    EditLock? LockFor(ResultSet? rows);

    IReadOnlyList<EditColumn> Columns { get; }

    // The table a save writes; null while a query result is locked.
    TableName? Table { get; }

    EditStart GetEditStart(ResultSet? rows, long row, int column);

    // False for a query result row whose values would not copy exactly, as PostgreSQL's text for a float.
    bool CopiesExactly(ResultSet? rows, long row);

    // One column's stored values with their kinds, for rowCount rows from firstRow, as a key names a row in the file.
    IReadOnlyList<StoredValue> GetStoredValues(ResultSet? rows, int column, long firstRow, int rowCount);

    CoreError? Check(int column, CellEdit edit, bool newRow);

    // Records a cell the user committed; throws a TableProException whose Code the app words when it cannot be held.
    EditSummary SetCell(ResultSet? rows, long row, int column, CellEdit edit);

    EditSummary InsertRow();

    EditSummary DuplicateRows(ResultSet? rows, IReadOnlyList<long> places);

    EditSummary DeleteRows(ResultSet? rows, IReadOnlyList<long> places);

    EditSummary RestoreRows(ResultSet? rows, IReadOnlyList<long> places);

    EditSummary Undo();

    EditSummary Redo();

    EditSummary Discard();

    EditSummary Pending { get; }

    // The pending edits laid over `rows`, by place, which the grid draws.
    PendingOverlay Overlay(ResultSet? rows);

    // A pending binary value's first maxBytes and its whole length, by its place in the overlay; null for any other cell.
    CellBytes? GetPendingBytes(ResultSet? rows, long row, int column, long maxBytes);

    // The statements a save would run now, its Safe Mode gate and how many rows it deletes.
    SavePreview Preview();

    // Saves the pending changes; the tracker settles on the outcome. Confirmed answers Safe Mode's question.
    Task<RowSaveOutcome> SaveAsync(ResultSet? rows, bool confirmed, CancellationToken cancellationToken);

    // Grid rows (the data rows, then the new rows) under result columns in the order the grid shows them, with the
    // pending edits laid over. A copy of every row can stall a window, so these run off the UI thread.
    GridCopy Copy(ResultSet? rows, IReadOnlyList<long> places, IReadOnlyList<int> columns, GridCopyFormat format);

    // The table Copy as INSERT writes into: a table tab's, or the one a query result traced to.
    bool CopiesInserts { get; }

    GridCopy CopyAsInsert(ResultSet? rows, IReadOnlyList<long> places, IReadOnlyList<int> columns);

    GridCopy CopyInClause(ResultSet? rows, IReadOnlyList<long> places, int column);

    // inOrder are result columns as the grid shows them, from the one the paste starts at; off the UI thread.
    PasteRead ReadPaste(PasteSource source, IReadOnlyList<int> inOrder, bool atCell);

    // The rows as new rows after the data, one undo step.
    EditSummary InsertPasted(IPastedRows rows);
}

// A table's foreign keys both ways, read once; what a row of a page leads to is worked out from them.
public interface ITableKeys : IDisposable
{
    // `rows` is the page the row is in, null when no set is shown.
    RowReferences ReferencesAt(ResultSet? rows, long row, string? column);

    FollowedReference Follow(ResultSet? rows, long row, RowReferenceChoice choice);

    ForeignKeyTarget? SingleColumnTarget(string column);
}

// A tab's own connection, so a transaction holds from one run to the next.
public interface ITabEditor : IAsyncDisposable
{
    // What the runs so far left on the connection, which goes with it.
    IReadOnlyList<SessionStateKind> Held { get; }

    // What went with the lost connection, null while it is there; it is never opened again by itself.
    SessionLoss? Loss { get; }

    // Ends once the driver finds an idle connection lost, which few of them watch for. The editor's close cancels it.
    Task WaitForLossAsync();

    ITabRun Run(string sql, QueryOptions options, CancellationToken cancellationToken);

    ITabScriptRun RunScript(
        IReadOnlyList<ScriptBatch> batches,
        BatchErrorPolicy policy,
        QueryOptions options,
        CancellationToken cancellationToken);

    // Where an unqualified name resolves now, as the server last said, a typed USE included; null where not followed.
    string? Database { get; }

    // Keeps the transaction; an engine that binds the database at connect refuses with driver.unsupported.
    Task UseDatabaseAsync(string database, CancellationToken cancellationToken);
}

// One Batch event per batch the run reached, then Finished; a ResultSet entry's set is read by its index.
public interface ITabScriptRun : IDisposable
{
    IAsyncEnumerable<ScriptEvent> ReadEventsAsync(CancellationToken cancellationToken);

    ResultSet? GetResultSet(int setIndex);

    // The tab keeps the set no more, so the core lets go of its rows.
    void ReleaseSet(int setIndex);

    void Cancel();
}

public interface ITabRun : IDisposable
{
    IAsyncEnumerable<QueryEvent> ReadEventsAsync(CancellationToken cancellationToken);

    ResultSet? GetResultSet(int index);

    // The tab shows the set no more, so the core lets go of its rows.
    void ReleaseSet(int index);

    void Cancel();
}

// A tab's hold on the session its workspace shares, taken here and let go by ReleaseAsync.
public sealed class CoreTabSession : ITabSession
{
    private readonly SessionShare<DatabaseSession> _share;

    public CoreTabSession(SessionShare<DatabaseSession> share)
    {
        ArgumentNullException.ThrowIfNull(share);
        _share = share.Hold();
    }

    public string Name => _share.Session.Name;

    public string EngineId => _share.Session.EngineId;

    public bool IsReadOnly => _share.Session.IsReadOnly;

    public bool SpeaksSql => _share.Session.SpeaksSql;

    public DatabaseLayout Layout => _share.Session.Layout;

    public string? Database => _share.Session.Database;

    public ServerIdentity? Server => _share.Session.Server;

    public async Task<ITabEditor> OpenEditorAsync(string? database, CancellationToken cancellationToken) =>
        new CoreTabEditor(await _share.Session.OpenEditorAsync(database, cancellationToken).ConfigureAwait(true));

    public Task<IReadOnlyList<SchemaEntry>> GetDatabasesAsync(CancellationToken cancellationToken) =>
        _share.Session.GetDatabasesAsync(cancellationToken);

    public async Task<TablePageRead> ReadTablePageAsync(
        TableName table,
        ColumnSort? sort,
        TableFilter? filter,
        long limit,
        long offset,
        IPageResume? continuation,
        CancellationToken cancellationToken)
    {
        var page = await _share.Session.ReadTablePageAsync(
                table, sort, filter, limit, offset, (continuation as CorePageResume)?.Resume, cancellationToken)
            .ConfigureAwait(true);
        return new TablePageRead(
            new CoreTabRun(page.Run, page),
            page.VisibleColumns,
            page.CanSeek,
            page.ViewSql,
            () => page.NextPage() is { } next ? new CorePageResume(next) : null);
    }

    public Task<long> CountRowsAsync(TableName table, TableFilter? filter, CancellationToken cancellationToken) =>
        _share.Session.CountRowsAsync(table, filter, cancellationToken);

    public Task<RowEstimate?> EstimateRowsAsync(TableName table, CancellationToken cancellationToken) =>
        _share.Session.EstimateRowsAsync(table, cancellationToken);

    public Task<FilterChoices> GetFilterChoicesAsync(TableName table, CancellationToken cancellationToken) =>
        _share.Session.GetFilterChoicesAsync(table, cancellationToken);

    public Task<TableInfo> GetTableInfoAsync(TableName table, CancellationToken cancellationToken) =>
        _share.Session.GetTableInfoAsync(table, cancellationToken);

    public Task<TableStructure> GetStructureAsync(
        TableName table,
        ObjectKind kind,
        CancellationToken cancellationToken) =>
        _share.Session.GetStructureAsync(table, kind, cancellationToken);

    public Task<ObjectSource?> GetObjectDefinitionAsync(ObjectEntry entry, CancellationToken cancellationToken) =>
        _share.Session.GetObjectDefinitionAsync(entry, cancellationToken);

    public Task<SchemaDiagram> ReadDiagramAsync(
        string? schema,
        IProgress<DiagramReadProgress>? progress,
        CancellationToken cancellationToken) =>
        _share.Session.ReadDiagramAsync(schema, progress, cancellationToken);

    public RunGate GateRun(string sql) => _share.Session.GateRun(sql);

    public bool ChangesCatalog(string sql) => _share.Session.ChangesCatalog(sql);

    public ScriptPlan PlanScript(string sql) => _share.Session.PlanScript(sql);

    public Range? StatementAt(string sql, int caret) => _share.Session.StatementAt(sql, caret);

    public string? SortedQuery(string sql, IReadOnlyList<string> columns, int column, bool ascending) =>
        _share.Session.SortedQuery(sql, columns, column, ascending);

    public async Task<ITableEditor> OpenTableEditorAsync(
        TableName table,
        bool refresh,
        CancellationToken cancellationToken) =>
        new CoreTableEditor(
            await _share.Session.OpenTableEditorAsync(table, refresh, cancellationToken).ConfigureAwait(true));

    public async Task<ITableEditor> OpenResultEditorAsync(
        string sql,
        ResultSet? rows,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(sql);
        if (rows is null)
        {
            throw new TableProException(CoreTableEditor.RowsGone);
        }

        return new CoreTableEditor(
            await _share.Session.OpenResultEditorAsync(sql, rows, cancellationToken).ConfigureAwait(true));
    }

    public async Task<ITableKeys> ReadTableKeysAsync(TableName table, CancellationToken cancellationToken) =>
        new CoreTableKeys(await _share.Session.ReadTableKeysAsync(table, cancellationToken).ConfigureAwait(true));

    public Task<ForeignKeyLookupResult> LookupForeignKeyAsync(
        ITableKeys keys,
        string column,
        string searchTerm,
        IReadOnlyList<string>? labelColumns,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(keys);
        if (keys is not CoreTableKeys core)
        {
            throw new ArgumentException("Keys did not come from this session.", nameof(keys));
        }

        return _share.Session.LookupForeignKeyAsync(core.Handle, column, searchTerm, labelColumns, cancellationToken);
    }

    public GridCopy CopyInClause(ResultSet rows, IReadOnlyList<long> places, int column) =>
        _share.Session.CopyResultInClause(rows, places, column);

    public async Task<ITableDesigner> OpenTableDesignerAsync(
        TableName? table,
        string? schema,
        CancellationToken cancellationToken) =>
        new CoreTableDesigner(
            await _share.Session.OpenTableDesignerAsync(table, schema, cancellationToken).ConfigureAwait(true));

    public Task<IReadOnlyList<ObjectEntry>> GetObjectsAsync(ObjectScope scope, CancellationToken cancellationToken) =>
        _share.Session.GetObjectsAsync(scope, cancellationToken);

    public ValueTask ReleaseAsync() => _share.ReleaseAsync();
}

internal sealed class CoreTableDesigner(TableDesigner designer) : ITableDesigner
{
    public TableDraft StartingDraft() => designer.StartingDraft();

    public DesignerAbilities Abilities(TableDraft draft) => designer.Abilities(draft);

    public DesignerPlan Plan(TableDraft draft) => designer.Plan(draft);

    public Task<TableSaveOutcome> RunAsync(DesignerPlan plan, bool confirmed, CancellationToken cancellationToken) =>
        designer.RunAsync(plan, confirmed, cancellationToken);

    public Task<IReadOnlyList<CharacterSet>> CharacterSetsAsync(CancellationToken cancellationToken) =>
        designer.CharacterSetsAsync(cancellationToken);

    public SyntaxProblem? ExpressionProblem(string text) => designer.ExpressionProblem(text);

    public void Dispose() => designer.Dispose();
}

internal sealed class CoreTableKeys(TableKeys keys) : ITableKeys
{
    public TableKeys Handle => keys;

    public RowReferences ReferencesAt(ResultSet? rows, long row, string? column) =>
        rows is null ? RowReferences.None : keys.GetRowReferences(rows, row, column);

    public FollowedReference Follow(ResultSet? rows, long row, RowReferenceChoice choice)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return keys.Follow(rows, row, choice);
    }

    public ForeignKeyTarget? SingleColumnTarget(string column) => keys.SingleColumnTarget(column);

    public void Dispose() => keys.Dispose();
}

internal sealed class CoreTableEditor(TableEditor editor) : ITableEditor
{
    // Rows read at a time for their kinds, so a page of any size takes a bounded window.
    private const int KindWindow = 4096;

    // The rows the edits name are gone, as when the page went before its save was planned.
    internal static readonly CoreError RowsGone = new(
        "edit.out_of_range", ["edit.out_of_range"], "The page's rows are no longer held.", null, null);

    public EditLock? Lock => editor.Lock;

    // With no set shown there is no row to edit, so nothing of a page can lock it.
    public EditLock? LockFor(ResultSet? rows) => rows is null ? null : editor.LockFor(rows);

    public IReadOnlyList<EditColumn> Columns => editor.Columns;

    public TableName? Table => editor.Table;

    public EditStart GetEditStart(ResultSet? rows, long row, int column) =>
        rows is null ? EditStart.Locked.Instance : editor.GetEditStart(rows, row, column);

    public bool CopiesExactly(ResultSet? rows, long row) => rows is null || editor.CopiesExactly(rows, row);

    // A window holds the kinds; the text is the whole value, which a window cuts.
    public IReadOnlyList<StoredValue> GetStoredValues(ResultSet? rows, int column, long firstRow, int rowCount)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(rowCount);
        if (rows is null)
        {
            throw new TableProException(RowsGone);
        }

        var values = new StoredValue[rowCount];
        try
        {
            using var cursor = rows.OpenCursor();
            for (var start = 0; start < rowCount; start += KindWindow)
            {
                var count = Math.Min(KindWindow, rowCount - start);
                var window = cursor.Fetch(firstRow + start, count, column, 1, maxCharacters: 1);
                if (window.RowCount < count || window.ColumnCount < 1)
                {
                    throw new TableProException(RowsGone);
                }

                for (var row = 0; row < count; row++)
                {
                    var kind = window.GetKind(row, 0);
                    values[start + row] = window.IsNull(row, 0)
                        ? new StoredValue(kind, null)
                        : new StoredValue(kind, rows.GetCellText(firstRow + start + row, column));
                }
            }
        }
        catch (ObjectDisposedException)
        {
            throw new TableProException(RowsGone);
        }

        return values;
    }

    public CoreError? Check(int column, CellEdit edit, bool newRow) => editor.Check(column, edit, newRow);

    public EditSummary SetCell(ResultSet? rows, long row, int column, CellEdit edit) =>
        rows is null ? throw new TableProException(RowsGone) : editor.SetCell(rows, row, column, edit);

    public EditSummary InsertRow() => editor.InsertRow();

    public EditSummary DuplicateRows(ResultSet? rows, IReadOnlyList<long> places) =>
        rows is null ? throw new TableProException(RowsGone) : editor.DuplicateRows(rows, places);

    public EditSummary DeleteRows(ResultSet? rows, IReadOnlyList<long> places) =>
        rows is null ? throw new TableProException(RowsGone) : editor.DeleteRows(rows, places);

    public EditSummary RestoreRows(ResultSet? rows, IReadOnlyList<long> places) =>
        rows is null ? throw new TableProException(RowsGone) : editor.RestoreRows(rows, places);

    public EditSummary Undo() => editor.Undo();

    public EditSummary Redo() => editor.Redo();

    public EditSummary Discard() => editor.Discard();

    public EditSummary Pending => editor.Pending;

    // No set shown means nothing to lay over, so the overlay is empty.
    public PendingOverlay Overlay(ResultSet? rows) => rows is null ? EmptyOverlay : editor.Overlay(rows);

    public CellBytes? GetPendingBytes(ResultSet? rows, long row, int column, long maxBytes) =>
        rows is null ? null : editor.GetPendingBytes(rows, row, column, maxBytes);

    public SavePreview Preview() => editor.Preview();

    public Task<RowSaveOutcome> SaveAsync(ResultSet? rows, bool confirmed, CancellationToken cancellationToken) =>
        rows is null ? throw new TableProException(RowsGone) : editor.SaveAsync(rows, confirmed, cancellationToken);

    public GridCopy Copy(ResultSet? rows, IReadOnlyList<long> places, IReadOnlyList<int> columns, GridCopyFormat format) =>
        rows is null ? throw new TableProException(RowsGone) : editor.Copy(rows, places, columns, format);

    public bool CopiesInserts => editor.CopiesInserts;

    public GridCopy CopyAsInsert(ResultSet? rows, IReadOnlyList<long> places, IReadOnlyList<int> columns) =>
        rows is null ? throw new TableProException(RowsGone) : editor.CopyAsInsert(rows, places, columns);

    public GridCopy CopyInClause(ResultSet? rows, IReadOnlyList<long> places, int column) =>
        rows is null ? throw new TableProException(RowsGone) : editor.CopyInClause(rows, places, column);

    public PasteRead ReadPaste(PasteSource source, IReadOnlyList<int> inOrder, bool atCell) =>
        editor.ReadPaste(source, inOrder, atCell);

    public EditSummary InsertPasted(IPastedRows rows) => editor.InsertPasted(rows);

    public void Dispose() => editor.Dispose();

    private static readonly PendingOverlay EmptyOverlay = new([], [], [], []);
}

internal sealed class CorePageResume(PageResume resume) : IPageResume
{
    public PageResume Resume => resume;

    public void Dispose() => resume.Dispose();
}

internal sealed class CoreTabEditor(QueryEditor editor) : ITabEditor
{
    public IReadOnlyList<SessionStateKind> Held => editor.Held;

    public SessionLoss? Loss => editor.Loss;

    public Task WaitForLossAsync() => editor.WaitForLossAsync();

    public string? Database => editor.Database;

    public ITabRun Run(string sql, QueryOptions options, CancellationToken cancellationToken) =>
        new CoreTabRun(editor.Run(sql, options, cancellationToken));

    public ITabScriptRun RunScript(
        IReadOnlyList<ScriptBatch> batches,
        BatchErrorPolicy policy,
        QueryOptions options,
        CancellationToken cancellationToken) =>
        new CoreTabScriptRun(editor.RunScript(batches, policy, options, cancellationToken));

    public Task UseDatabaseAsync(string database, CancellationToken cancellationToken) =>
        editor.UseDatabaseAsync(database, cancellationToken);

    public ValueTask DisposeAsync() => editor.DisposeAsync();
}

// A table page's run also holds the page, which says where the next one resumes until the run is let go.
internal sealed class CoreTabRun(QueryRun run, IDisposable? page = null) : ITabRun
{
    public IAsyncEnumerable<QueryEvent> ReadEventsAsync(CancellationToken cancellationToken) =>
        run.ReadEventsAsync(cancellationToken);

    public ResultSet? GetResultSet(int index) => run.GetResultSet(index);

    public void ReleaseSet(int index) => run.ReleaseSet(index);

    public void Cancel() => run.Cancel();

    public void Dispose()
    {
        run.Dispose();
        page?.Dispose();
    }
}

internal sealed class CoreTabScriptRun(ScriptRun run) : ITabScriptRun
{
    public IAsyncEnumerable<ScriptEvent> ReadEventsAsync(CancellationToken cancellationToken) =>
        run.ReadEventsAsync(cancellationToken);

    public ResultSet? GetResultSet(int setIndex) => run.GetResultSet(setIndex);

    public void ReleaseSet(int setIndex) => run.ReleaseSet(setIndex);

    public void Cancel() => run.Cancel();

    public void Dispose() => run.Dispose();
}
