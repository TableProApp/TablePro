using System.Globalization;
using System.Runtime.CompilerServices;
using TablePro.DataGrid.Model;
using TablePro.Interop;
using GridCopy = TablePro.Interop.GridCopy;

namespace TablePro.App.Model.Tests;

// A point the code under test waits at until the test opens it; a cancel ends the wait as the core's calls end.
internal sealed class Gate(bool honorsCancel = true)
{
    private readonly TaskCompletionSource _reached = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource _opened = new(TaskCreationOptions.RunContinuationsAsynchronously);

    public Task Reached => _reached.Task;

    public void Open() => _opened.TrySetResult();

    public async Task PassAsync(CancellationToken cancellationToken)
    {
        _reached.TrySetResult();
        try
        {
            await _opened.Task.WaitAsync(honorsCancel ? cancellationToken : CancellationToken.None);
        }
        catch (OperationCanceledException)
        {
            // The UI thread runs a continuation after the cancel returns, not inside it.
            await Task.Yield();
            throw;
        }
    }
}

internal sealed class FakeSession : ITabSession
{
    public List<FakeEditor> Editors { get; } = [];

    public List<(ColumnSort? Sort, long Limit, long Offset)> Queries { get; } = [];

    // The filter each page read and each count was asked with.
    public List<TableFilter?> PageFilters { get; } = [];

    public List<TableFilter?> CountFilters { get; } = [];

    // The single-column key the table has, if any, and what its pickers looked up.
    public ForeignKeyTarget? KeyTarget { get; set; }

    public List<(string Column, string Term, IReadOnlyList<string>? Labels)> Lookups { get; } = [];

    // The run each page read started.
    public List<FakeRun> Pages { get; } = [];

    public Gate? Opening { get; set; }

    // Waited at by a page read before it starts its run.
    public Gate? Querying { get; set; }

    public Gate? Counting { get; set; }

    public Gate? Estimating { get; set; }

    // None by default, as an engine without statistics gives, so the server counts as it did before estimates.
    public RowEstimate? Estimate { get; set; }

    public CoreError? EstimateFailure { get; set; }

    public CoreError? CountFailure { get; set; }

    public int Estimates { get; private set; }

    // Waited at by the run of each page read.
    public Gate? PageReading { get; set; }

    public RunGate Verdict { get; set; } = new(false, [], false);

    public Func<string, int, Range?> Statement { get; set; } = (_, _) => null;

    public Func<string, IReadOnlyList<string>, int, bool, string?> Sorted { get; set; } = (_, _, _, _) => null;

    // The events a run of the SQL gives; the default is one empty set that completes.
    public Func<string, FakeRun> Script { get; set; } = _ => FakeRun.Rows(0);

    // Each editor opened from now on refuses a move to a database with it.
    public CoreError? DatabaseRefusal { get; set; }

    public long TableRows { get; set; }

    // The rows any filter picks.
    public long FilteredRows { get; set; }

    public bool RefusesSort { get; set; }

    // Any filter is refused, as one on a column the table no longer has is.
    public bool RefusesFilter { get; set; }

    // A filtered read the core built ends this way, as when the server refuses a raw SQL condition or Stop is pressed.
    public QueryOutcome? FilteredReadEnds { get; set; }

    // The rows a page holds when the byte limit cuts it.
    public long? CutAfter { get; set; }

    // The rows a read brings before it is stopped.
    public long? StopsAfter { get; set; }

    public QueryOutcome StoppedAs { get; set; } = new QueryOutcome.Cancelled();

    public FilterChoices Choices { get; set; } = new(
        [
            new FilterColumn(
                "ArtistId",
                [
                    FilterOperator.Equal,
                    FilterOperator.Less,
                    FilterOperator.Between,
                    FilterOperator.In,
                    FilterOperator.IsNull,
                ]),
            new FilterColumn(
                "Name",
                [
                    FilterOperator.Equal,
                    FilterOperator.Contains,
                    FilterOperator.In,
                    FilterOperator.IsNull,
                    FilterOperator.IsNotNull,
                ]),
        ],
        [FilterCombinator.And, FilterCombinator.Or],
        AcceptsRawSql: true);

    public CoreError? ChoicesFailure { get; set; }

    public int ChoicesReads { get; private set; }

    // The kind each structure read was asked for.
    public List<ObjectKind> StructureReads { get; } = [];

    public Gate? ReadingStructure { get; set; }

    public CoreError? StructureFailure { get; set; }

    public ObjectSource? Definition { get; set; }

    // What every key read gives; each read makes a new one, so a test tells a kept read from a new one.
    public RowReferences References { get; set; } = RowReferences.None;

    public FollowedReference Followed { get; set; } = new FollowedReference.Refused(ReferenceRefusal.UnevenKey, "fk");

    public CoreError? KeysFailure { get; set; }

    // The read ends as one the server stopped does.
    public bool KeysStopped { get; set; }

    public List<FakeKeys> KeyReads { get; } = [];

    // Every open gives this one, so a test sets it up before the page loads.
    public FakeTableEditor TableEditor { get; } = new();

    public CoreError? TableEditorFailure { get; set; }

    public Gate? OpeningTableEditor { get; set; }

    public int TableEditorOpens { get; private set; }

    public List<bool> TableEditorRefreshes { get; } = [];

    // A page query that fails, as a server that went away does.
    public CoreError? QueryFailure { get; set; }

    // The query the core gives for the whole table view, null where the engine cannot write one.
    public string? ViewSql { get; set; } = "SELECT * FROM \"Artist\"";

    public int GateRuns { get; private set; }

    public int Counts { get; private set; }

    public int Releases { get; private set; }

    public string Name => "Chinook";

    public string EngineId => "sqlite";

    public bool IsReadOnly { get; set; }

    public bool SpeaksSql { get; set; } = true;

    // A result no editor holds is a real set a fake cannot read, so a test of that copy goes through the interop tests.
    public GridCopy CopyInClause(ResultSet rows, IReadOnlyList<long> places, int column) =>
        throw new NotSupportedException();

    public DatabaseLayout Layout { get; set; } = DatabaseLayout.OneDatabase;

    public string? Database { get; set; }

    public ServerIdentity? Server { get; set; } = new("SQLite", "3.53.4", null, ServerKind.Library);

    // What GetDatabasesAsync lists.
    public List<SchemaEntry> ServerDatabases { get; } = [];

    // The database each editor was opened for, null for the connection's own.
    public List<string?> EditorDatabases { get; } = [];

    // The resume each page read was given.
    public List<IPageResume?> Resumes { get; } = [];

    // Set, each page read hands back a resume for the page after it, as a server-paged engine does.
    public bool PagesOnServer { get; set; }

    public async Task<ITabEditor> OpenEditorAsync(string? database, CancellationToken cancellationToken)
    {
        if (Opening is { } opening)
        {
            await opening.PassAsync(cancellationToken);
        }

        EditorDatabases.Add(database);
        if (database is not null && DatabaseRefusal is { } refusal)
        {
            throw new TableProException(refusal);
        }

        var editor = new FakeEditor(this) { Database = database ?? Database };
        Editors.Add(editor);
        return editor;
    }

    public Task<IReadOnlyList<SchemaEntry>> GetDatabasesAsync(CancellationToken cancellationToken) =>
        Task.FromResult<IReadOnlyList<SchemaEntry>>([.. ServerDatabases]);

    public async Task<TablePageRead> ReadTablePageAsync(
        TableName table,
        ColumnSort? sort,
        TableFilter? filter,
        long limit,
        long offset,
        IPageResume? continuation,
        CancellationToken cancellationToken)
    {
        Queries.Add((sort, limit, offset));
        Resumes.Add(continuation);
        PageFilters.Add(filter);
        if (Querying is { } querying)
        {
            await querying.PassAsync(cancellationToken);
        }

        if (sort is not null && RefusesSort)
        {
            throw new TableProException(Errors.Of("ffi.sort_unsupported"));
        }

        if (filter is not null && RefusesFilter)
        {
            throw new TableProException(Errors.Of("filter.unknown_column"));
        }

        if (QueryFailure is { } failure)
        {
            throw new TableProException(failure);
        }

        if (filter is not null && FilteredReadEnds is { } ending)
        {
            var ended = FakeRun.Ending(ending);
            Pages.Add(ended);
            return new TablePageRead(ended, 2, CanSeek: true, ViewSql);
        }

        if (CutAfter is { } kept)
        {
            var cut = FakeRun.CutForSize(kept);
            Pages.Add(cut);
            return new TablePageRead(cut, 2, CanSeek: true, ViewSql);
        }

        if (StopsAfter is { } arrived)
        {
            var stopped = FakeRun.Partial(arrived, StoppedAs);
            Pages.Add(stopped);
            return new TablePageRead(stopped, 2, CanSeek: true, ViewSql);
        }

        var page = FakeRun.Rows(Math.Clamp(RowsPicked(filter) - offset, 0, limit));
        page.Reading = PageReading;
        Pages.Add(page);
        if (PagesOnServer)
        {
            var next = offset + limit < RowsPicked(filter) ? new FakeResume(offset + limit) : null;
            return new TablePageRead(page, 2, CanSeek: false, ViewSql, () => next);
        }

        return new TablePageRead(page, 2, CanSeek: true, ViewSql);
    }

    public async Task<long> CountRowsAsync(TableName table, TableFilter? filter, CancellationToken cancellationToken)
    {
        Counts++;
        CountFilters.Add(filter);
        if (Counting is { } counting)
        {
            await counting.PassAsync(cancellationToken);
        }

        return CountFailure is { } failure ? throw new TableProException(failure) : RowsPicked(filter);
    }

    public async Task<RowEstimate?> EstimateRowsAsync(TableName table, CancellationToken cancellationToken)
    {
        Estimates++;
        if (Estimating is { } estimating)
        {
            await estimating.PassAsync(cancellationToken);
        }

        return EstimateFailure is { } failure ? throw new TableProException(failure) : Estimate;
    }

    public Task<FilterChoices> GetFilterChoicesAsync(TableName table, CancellationToken cancellationToken)
    {
        ChoicesReads++;
        return ChoicesFailure is { } failure
            ? Task.FromException<FilterChoices>(new TableProException(failure))
            : Task.FromResult(Choices);
    }

    public TableInfo Info { get; set; } = new(null, null, null, null, null);

    public CoreError? InfoFailure { get; set; }

    public int InfoReads { get; private set; }

    public Task<TableInfo> GetTableInfoAsync(TableName table, CancellationToken cancellationToken)
    {
        InfoReads++;
        return InfoFailure is { } failure
            ? Task.FromException<TableInfo>(new TableProException(failure))
            : Task.FromResult(Info);
    }

    // A new structure each read, so a test tells a kept one from one read again.
    public async Task<TableStructure> GetStructureAsync(
        TableName table,
        ObjectKind kind,
        CancellationToken cancellationToken)
    {
        StructureReads.Add(kind);
        if (ReadingStructure is { } reading)
        {
            await reading.PassAsync(cancellationToken);
        }

        if (StructureFailure is { } failure)
        {
            throw new TableProException(failure);
        }

        return new TableStructure([], [], [], $"CREATE TABLE {table.Name} (ArtistId INTEGER PRIMARY KEY)", []);
    }

    public Task<ObjectSource?> GetObjectDefinitionAsync(ObjectEntry entry, CancellationToken cancellationToken) =>
        Task.FromResult(Definition);

    public Task<SchemaDiagram> ReadDiagramAsync(
        string? schema,
        IProgress<DiagramReadProgress>? progress,
        CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public RunGate GateRun(string sql)
    {
        GateRuns++;
        return Verdict;
    }

    public Func<string, bool> Changes { get; set; } = _ => false;

    public bool ChangesCatalog(string sql) => Changes(sql);

    public Range? StatementAt(string sql, int caret) => Statement(sql, caret);

    // The default plans the whole text as one batch, as a single statement plans.
    public Func<string, ScriptPlan> Plan { get; set; } = sql => new ScriptPlan(
        [new PlannedBatch(new ScriptBatch(sql.Trim()), 0, sql.Length)],
        BatchErrorPolicy.StopScript,
        [],
        false,
        []);

    public int Plans { get; private set; }

    public ScriptPlan PlanScript(string sql)
    {
        Plans++;
        return Plan(sql);
    }

    // The events a script run gives for its batches; the default reports each as a command that completes.
    public Func<IReadOnlyList<ScriptBatch>, BatchErrorPolicy, FakeScriptRun> Scripted { get; set; } =
        (batches, _) => FakeScriptRun.Commands(batches.Count);

    public string? SortedQuery(string sql, IReadOnlyList<string> columns, int column, bool ascending) =>
        Sorted(sql, columns, column, ascending);

    public async Task<ITableEditor> OpenTableEditorAsync(
        TableName table,
        bool refresh,
        CancellationToken cancellationToken)
    {
        TableEditorOpens++;
        TableEditorRefreshes.Add(refresh);
        if (OpeningTableEditor is { } opening)
        {
            await opening.PassAsync(cancellationToken);
        }

        return TableEditorFailure is { } failure ? throw new TableProException(failure) : TableEditor;
    }

    // Every result editor open gives this one, so a test sets it up before the run.
    public FakeTableEditor ResultEditor { get; } = new();

    public CoreError? ResultEditorFailure { get; set; }

    // The statement each result editor was opened on.
    public List<string> ResultEditorOpens { get; } = [];

    public Task<ITableEditor> OpenResultEditorAsync(string sql, ResultSet? rows, CancellationToken cancellationToken)
    {
        ResultEditorOpens.Add(sql);
        return ResultEditorFailure is { } failure
            ? Task.FromException<ITableEditor>(new TableProException(failure))
            : Task.FromResult<ITableEditor>(ResultEditor);
    }

    // The designer each open hands out, the table's own while it is set.
    public FakeTableDesigner? Designer { get; set; }

    public Task<ITableDesigner> OpenTableDesignerAsync(
        TableName? table,
        string? schema,
        CancellationToken cancellationToken) =>
        Designer is { } designer
            ? Task.FromResult<ITableDesigner>(designer.Open())
            : Task.FromException<ITableDesigner>(new NotSupportedException());

    public Task<IReadOnlyList<ObjectEntry>> GetObjectsAsync(ObjectScope scope, CancellationToken cancellationToken) =>
        Task.FromResult<IReadOnlyList<ObjectEntry>>([]);

    public Task<ITableKeys> ReadTableKeysAsync(TableName table, CancellationToken cancellationToken)
    {
        if (KeysFailure is { } failure)
        {
            return Task.FromException<ITableKeys>(new TableProException(failure));
        }

        if (KeysStopped)
        {
            return Task.FromException<ITableKeys>(new OperationCanceledException());
        }

        var keys = new FakeKeys(this);
        KeyReads.Add(keys);
        return Task.FromResult<ITableKeys>(keys);
    }

    public Task<ForeignKeyLookupResult> LookupForeignKeyAsync(
        ITableKeys keys,
        string column,
        string searchTerm,
        IReadOnlyList<string>? labelColumns,
        CancellationToken cancellationToken)
    {
        Lookups.Add((column, searchTerm, labelColumns));
        return Task.FromResult(new ForeignKeyLookupResult([], [], [], true, true, true, false, 0));
    }

    public ValueTask ReleaseAsync()
    {
        Releases++;
        return ValueTask.CompletedTask;
    }

    private long RowsPicked(TableFilter? filter) => filter is null ? TableRows : FilteredRows;
}

// The page a server-paged read resumes at, by the offset it stands for.
internal sealed class FakeResume(long offset) : IPageResume
{
    public long Offset => offset;

    public bool Disposed { get; private set; }

    public void Dispose() => Disposed = true;
}

internal sealed class FakeKeys(FakeSession session) : ITableKeys
{
    public List<(long Row, string? Column)> Asked { get; } = [];

    public bool IsDisposed { get; private set; }

    public List<(long Row, RowReferenceChoice Choice)> Follows { get; } = [];

    public RowReferences ReferencesAt(ResultSet? rows, long row, string? column)
    {
        Asked.Add((row, column));
        return session.References;
    }

    public FollowedReference Follow(ResultSet? rows, long row, RowReferenceChoice choice)
    {
        Follows.Add((row, choice));
        return session.Followed;
    }

    public ForeignKeyTarget? SingleColumnTarget(string column) =>
        session.KeyTarget is { } target && target.Column == column ? target : null;

    public void Dispose() => IsDisposed = true;
}

internal sealed class FakeEditor(FakeSession session) : ITabEditor
{
    public List<string> Runs { get; } = [];

    public List<FakeRun> Started { get; } = [];

    public IReadOnlyList<SessionStateKind> Held { get; set; } = [];

    public SessionLoss? Loss { get; set; }

    // Set without the flag to continue elsewhere, so the tab hears of it before Lose returns, as on the UI thread.
    private readonly TaskCompletionSource _lost = new();

    // Lost as a driver that watches an idle connection finds it; Loss alone is one only the next run finds.
    public void Lose(SessionLoss loss)
    {
        Loss = loss;
        _lost.TrySetResult();
    }

    public Task WaitForLossAsync() => _lost.Task;

    public Gate? Disposing { get; set; }

    public int Disposals { get; private set; }

    // Each database UseDatabaseAsync moved the editor to.
    public List<string> Databases { get; } = [];

    // Set, the move to a database fails with it.
    public CoreError? DatabaseRefusal { get; set; }

    public string? Database { get; set; }

    public ITabRun Run(string sql, QueryOptions options, CancellationToken cancellationToken)
    {
        Runs.Add(sql);
        var run = session.Script(sql);
        Started.Add(run);
        return run;
    }

    public List<(IReadOnlyList<ScriptBatch> Batches, BatchErrorPolicy Policy)> Scripts { get; } = [];

    public List<FakeScriptRun> ScriptsStarted { get; } = [];

    public ITabScriptRun RunScript(
        IReadOnlyList<ScriptBatch> batches,
        BatchErrorPolicy policy,
        QueryOptions options,
        CancellationToken cancellationToken)
    {
        Scripts.Add((batches, policy));
        var run = session.Scripted(batches, policy);
        ScriptsStarted.Add(run);
        return run;
    }

    public Task UseDatabaseAsync(string database, CancellationToken cancellationToken)
    {
        Databases.Add(database);
        if (DatabaseRefusal is { } refusal)
        {
            return Task.FromException(new TableProException(refusal));
        }

        Database = database;
        return Task.CompletedTask;
    }

    public async ValueTask DisposeAsync()
    {
        Disposals++;
        _lost.TrySetCanceled();
        if (Disposing is { } disposing)
        {
            await disposing.PassAsync(CancellationToken.None);
        }
    }
}

internal sealed class FakeRun(IReadOnlyList<QueryEvent> events) : ITabRun
{
    private static readonly ResultColumn[] Columns =
    [
        new("id", "INTEGER", ValueKind.Integer),
        new("name", "TEXT", ValueKind.Text),
    ];

    // Waited at before the last event, as a run waits for the server.
    public Gate? Reading { get; set; }

    public int Cancels { get; private set; }

    public int Disposals { get; private set; }

    public static FakeRun Rows(long rows, TransactionState transaction = TransactionState.Idle) => new(
    [
        new QueryEvent.ResultSetStarted(0, Columns),
        new QueryEvent.ResultSetFinished(0, rows, null, Truncation.Complete),
        new QueryEvent.Finished(new QueryOutcome.Completed(TimeSpan.FromMilliseconds(12)), transaction),
    ]);

    public static FakeRun Ending(QueryOutcome outcome) => new(
    [
        new QueryEvent.Finished(outcome, TransactionState.Idle),
    ]);

    public static FakeRun Partial(long rows, QueryOutcome outcome) => new(
    [
        new QueryEvent.ResultSetStarted(0, Columns),
        new QueryEvent.ResultSetFinished(0, rows, null, Truncation.Complete),
        new QueryEvent.Finished(outcome, TransactionState.Idle),
    ]);

    public static FakeRun CutForSize(long rows) => new(
    [
        new QueryEvent.ResultSetStarted(0, Columns),
        new QueryEvent.ByteLimitReached(0, rows, 256_000_000),
        new QueryEvent.ResultSetFinished(0, rows, null, Truncation.Complete),
        new QueryEvent.Finished(new QueryOutcome.Completed(TimeSpan.FromMilliseconds(12)), TransactionState.Idle),
    ]);

    public static FakeRun Script() => new(
    [
        new QueryEvent.ResultSetStarted(0, Columns),
        new QueryEvent.ResultSetFinished(0, 3, null, Truncation.Complete),
        new QueryEvent.ResultSetStarted(1, Columns),
        new QueryEvent.ResultSetFinished(1, 4, null, Truncation.Complete),
        new QueryEvent.Finished(new QueryOutcome.Completed(TimeSpan.FromMilliseconds(12)), TransactionState.Idle),
    ]);

    public async IAsyncEnumerable<QueryEvent> ReadEventsAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        for (var index = 0; index < events.Count; index++)
        {
            if (index == events.Count - 1 && Reading is { } reading)
            {
                await reading.PassAsync(cancellationToken);
            }

            yield return events[index];
        }
    }

    public List<int> Released { get; } = [];

    // A fake run's sets live in no core.
    public ResultSet? GetResultSet(int index) => null;

    public void ReleaseSet(int index) => Released.Add(index);

    public void Cancel() => Cancels++;

    public void Dispose() => Disposals++;
}

// Reads a run as the results pane does, and keeps what it was asked to show.
internal sealed class FakeResults : IResultsView
{
    public List<string> Shown { get; } = [];

    public GridSort Sort { get; set; } = GridSort.None;

    public GridSort RunSort { get; private set; } = GridSort.None;

    public IReadOnlyList<ResultColumn> Columns { get; private set; } = [];

    public int ResultSetCount { get; private set; }

    public long RowCount { get; private set; }

    public long ShownRowCount => RowCount;

    public TransactionState Transaction { get; private set; }

    public QueryOutcome? Outcome { get; private set; }

    public long? RowsAffected { get; private set; }

    public ResultSet? ShownSet => null;

    public long? SizeLimit { get; private set; }

    public bool SortsHeldRows { get; set; } = true;

    public event EventHandler? ShownSetChanged;

    public int KeptSets { get; private set; }

    public GridPlace Place { get; set; } = new(null, 0, 0, SelectionKind.Cells);

    // The place each page put in for the rows shown was given.
    public List<GridPlace> Placed { get; } = [];

    public void ShowInPlace(PageRows page, GridPlace place)
    {
        Shown.Add("in place");
        Placed.Add(place);
        ResultSetCount = 1;
        RowCount = page.Result.Rows;
        SizeLimit = page.Result.SizeLimit;
        Outcome = page.Outcome;
        ShownSetChanged?.Invoke(this, EventArgs.Empty);
    }

    public void ShowReadFailed(QueryOutcome outcome) => Shown.Add("read failed");

    public async Task ShowRunAsync(ITabRun run, GridSort sort, int visibleColumns, int keptSets,
        CancellationToken cancellationToken)
    {
        Shown.Add("run");
        RunSort = sort;
        KeptSets = keptSets;
        ResultSetCount = 0;
        Outcome = null;
        RowsAffected = null;
        SizeLimit = null;
        long? rows = null;
        await foreach (var queryEvent in run.ReadEventsAsync(cancellationToken))
        {
            switch (queryEvent)
            {
                case QueryEvent.ResultSetStarted started:
                    ResultSetCount++;
                    Columns = started.Columns;
                    break;
                case QueryEvent.ResultSetFinished ended:
                    rows ??= ended.RowCount;
                    break;
                case QueryEvent.ByteLimitReached bytes:
                    SizeLimit ??= bytes.LimitBytes;
                    break;
                case QueryEvent.CommandCompleted { RowsAffected: { } affected }:
                    RowsAffected = (RowsAffected ?? 0) + affected;
                    break;
                case QueryEvent.Finished finished:
                    Transaction = finished.Transaction;
                    RowCount = rows ?? 0;
                    Outcome = finished.Outcome;
                    break;
                default:
                    break;
            }
        }
    }

    public ScriptLog? Log { get; private set; }

    // As the pane does: the log takes each event, the limit's sets go back to the run, and the counts follow the log.
    public async Task ShowScriptAsync(ITabScriptRun run, ScriptLog log, CancellationToken cancellationToken)
    {
        Shown.Add("script");
        Log = log;
        ResultSetCount = 0;
        Outcome = null;
        RowsAffected = null;
        await foreach (var scriptEvent in run.ReadEventsAsync(cancellationToken))
        {
            log.Apply(scriptEvent, out var released);
            foreach (var set in released)
            {
                run.ReleaseSet(set);
            }

            if (scriptEvent is ScriptEvent.Finished)
            {
                ResultSetCount = log.ResultSetCount;
                RowCount = log.RowCount;
                Transaction = log.Transaction;
                RowsAffected = log.RowsAffected;
                Outcome = log.Outcome;
            }
        }
    }

    public Task<bool> SortHeldRowsAsync(GridSort sort, CancellationToken cancellationToken)
    {
        Shown.Add("sort held");
        if (SortsHeldRows)
        {
            Sort = sort;
        }

        return Task.FromResult(SortsHeldRows);
    }

    public void ShowError(CoreError failure) => Shown.Add("error " + failure.Code);

    public void Clear()
    {
        Shown.Add("clear");
        ShownSetChanged?.Invoke(this, EventArgs.Empty);
    }
}

internal sealed class FakeQueryView : IQueryTabView
{
    public List<string> Shown { get; } = [];

    public string SelectedText { get; set; } = string.Empty;

    public int? SelectedTextStart { get; set; }

    public string WholeText { get; set; } = "select * from Artist";

    public string DocumentText => WholeText;

    public int Caret { get; set; }

    public IReadOnlyList<int> FoldedLines { get; set; } = [];

    public string TimedOutMessage => "timed out";

    public Func<RunGate, Task<bool>> Confirm { get; set; } = _ => Task.FromResult(true);

    public bool RollsBack { get; set; } = true;

    public bool CanCommit { get; private set; }

    public string WordError(CoreError failure) => "worded " + failure.Code;

    public void SelectStatement(int start, int length) => Shown.Add($"selected {start} {length}");

    public void ShowNoStatement() => Shown.Add("no statement");

    public void ShowErrorPosition(int offset) => Shown.Add($"error at {offset}");

    public void ShowRefused() => Shown.Add("refused");

    public void ShowScriptNeedsNoTransaction() => Shown.Add("transaction open");

    public void ShowScriptUndone() => Shown.Add("script undone");

    public void ShowScriptNotUndone() => Shown.Add("script not undone");

    public void ShowSessionLost(SessionLoss loss) => Shown.Add("stopped, lost " + Words(loss));

    public void ShowSessionLeft(string database, IReadOnlyList<SessionStateKind> kinds) =>
        Shown.Add($"stopped, moves to {database} without {string.Join(' ', kinds)}");

    public void ShowRunLost(CoreError failure, SessionLoss loss) => Shown.Add($"{failure.Code}, lost {Words(loss)}");

    private static string Words(SessionLoss loss) =>
        string.Join(' ', loss.Kinds.Select(kind => kind.ToString()).Prepend(loss.InTransaction ? "transaction" : "no transaction"));

    public void ShowSortedHeld(long rows) => Shown.Add($"sorted held {rows}");

    public void ShowTransaction(TransactionState state, bool changed, bool canCommit)
    {
        CanCommit = canCommit;
        Shown.Add($"transaction {state}");
    }

    public void ShowRunning(bool running) => Shown.Add(running ? "running" : "idle");

    public Task<bool> ConfirmWritesAsync(RunGate gate, string connection)
    {
        Shown.Add("asked " + connection);
        return Confirm(gate);
    }

    public Task<bool> ConfirmRollBackAsync() => Task.FromResult(RollsBack);

    public void CloseEditor() => Shown.Add("editor closed");
}

internal sealed class FakeTableView : ITableTabView
{
    public TableTab? Tab { get; set; }

    public SaveBeforeClose RowsAnswer { get; set; } = SaveBeforeClose.Cancel;

    public int RowsAsked { get; private set; }

    public Task<SaveBeforeClose> AskSaveRowsBeforeStructureAsync(string tab)
    {
        RowsAsked++;
        return Task.FromResult(RowsAnswer);
    }

    public int FiltersFollowed { get; private set; }

    public void ShowFilterFollowed() => FiltersFollowed++;

    // The page each pager update drew.
    public List<TablePage> Pagers { get; } = [];

    public List<string> Shown { get; } = [];

    public List<ReloadReason> ReloadsAsked { get; } = [];

    public List<(string Table, int Rows)> DeletesAsked { get; } = [];

    public List<IReadOnlyList<PlannedStatement>> SavesAsked { get; } = [];

    public List<(IReadOnlyList<PlannedStatement> Statements, CoreError? Failure)> Previews { get; } = [];

    public List<(CoreError Failure, bool Incomplete)> Failures { get; } = [];

    public List<EditRefusal> Refusals { get; } = [];

    public List<int> Focused { get; } = [];

    // What each recovered notice said: the changes put back, the ones still waiting, and whether Save waits.
    public List<(int Restored, int Waiting, bool SaveBlocked)> Recovered { get; } = [];

    public bool ShowsAllRows { get; set; } = true;

    public bool CommitsOpenEdit { get; set; } = true;

    public bool HasOpenEdit { get; set; }

    public CellDraft? OpenDraft { get; set; }

    public int SessionWrites { get; private set; }

    // What the window does as it writes the session file before a save.
    public Action? OnSessionWrite { get; set; }

    public void WriteSessionNow()
    {
        SessionWrites++;
        OnSessionWrite?.Invoke();
    }

    // What keeping the open editor's text does, as the grid raises CellEditCommitting.
    public Action? OnCommit { get; set; }

    public bool? OffersSave { get; private set; }

    public SaveBeforeClose ReloadAnswer { get; set; } = SaveBeforeClose.DontSave;

    // Whether each question before a reload offered Save.
    public List<bool> ReloadsOfferSave { get; } = [];

    public bool Discards { get; set; } = true;

    public SaveBeforeClose CloseAnswer { get; set; } = SaveBeforeClose.Save;

    public bool ConfirmsDelete { get; set; } = true;

    public bool ConfirmsSave { get; set; } = true;

    public bool ConfirmsPaste { get; set; } = true;

    public List<long> PastesAsked { get; } = [];

    public Task<bool> ConfirmPasteAsync(long rows)
    {
        PastesAsked.Add(rows);
        return Task.FromResult(ConfirmsPaste);
    }

    public int EditsShown { get; private set; }

    public int ClosesAsked { get; private set; }

    public int SavesCancelled { get; private set; }

    // A connected tab on screen that nothing holds.
    public AutoRefreshHost AutoRefreshHost { get; set; } = new(
        WindowIsVisible: true,
        IsSelected: true,
        IsConnected: true,
        ShowsRows: true,
        HoldsTransaction: false,
        HasPendingDrops: false,
        HasOpenPopup: false,
        IsDragging: false,
        HasSelection: false);

    public List<CoreError> StructureFailures { get; } = [];

    public List<CoreError> ChoicesFailures { get; } = [];

    public void ShowRunning(bool running) => UpdatePager();

    public void UpdatePager()
    {
        if (Tab is { } tab)
        {
            Pagers.Add(tab.Page);
        }
    }

    public Task<bool> ConfirmAllRowsAsync(long total) => Task.FromResult(ShowsAllRows);

    public void ShowEdits() => EditsShown++;

    public void ShowSaving(bool saving) => Shown.Add(saving ? "saving" : "saved");

    public void ShowEditRefusal(EditRefusal refusal) => Refusals.Add(refusal);

    public void ShowSaveCancelled() => SavesCancelled++;

    public bool CommitOpenEdit()
    {
        if (!CommitsOpenEdit || !HasOpenEdit)
        {
            return CommitsOpenEdit;
        }

        HasOpenEdit = false;
        OnCommit?.Invoke();
        return true;
    }

    public void FocusRow(int row) => Focused.Add(row);

    public Task<SaveBeforeClose> AskSaveBeforeReloadAsync(ReloadReason reason, string table, bool offerSave)
    {
        ReloadsAsked.Add(reason);
        ReloadsOfferSave.Add(offerSave);
        return Task.FromResult(ReloadAnswer);
    }

    public Task<bool> ConfirmDiscardAsync() => Task.FromResult(Discards);

    public int OpenEditsDiscarded { get; private set; }

    public void DiscardOpenEdit()
    {
        HasOpenEdit = false;
        OpenEditsDiscarded++;
    }

    public Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave)
    {
        ClosesAsked++;
        OffersSave = offerSave;
        return Task.FromResult(CloseAnswer);
    }

    // What happens while the question is up, as a close from elsewhere.
    public Action? OnDeleteAsked { get; set; }

    public Task<bool> ConfirmDeleteAsync(string table, int rows)
    {
        DeletesAsked.Add((table, rows));
        OnDeleteAsked?.Invoke();
        return Task.FromResult(ConfirmsDelete);
    }

    public Task<bool> ConfirmSaveAsync(string connection, IReadOnlyList<PlannedStatement> statements)
    {
        SavesAsked.Add(statements);
        return Task.FromResult(ConfirmsSave);
    }

    public Task ShowPreviewAsync(IReadOnlyList<PlannedStatement> statements, CoreError? failure)
    {
        Previews.Add((statements, failure));
        return Task.CompletedTask;
    }

    public Task ShowSaveFailedAsync(CoreError failure, bool incomplete)
    {
        Failures.Add((failure, incomplete));
        return Task.CompletedTask;
    }

    public void ShowStructureFailed(CoreError failure) => StructureFailures.Add(failure);

    public void ShowFilterChoicesFailed(CoreError failure) => ChoicesFailures.Add(failure);

    // What the last failed read offered.
    public Func<Task>? ReadAgain { get; set; }

    public void OfferReadAgain(Func<Task> readAgain) => ReadAgain = readAgain;

    public List<CoreError> InfoFailures { get; } = [];

    public void ShowTableInfoFailed(CoreError failure) => InfoFailures.Add(failure);

    public void ShowRecovered(int restored, int waiting, bool saveBlocked) =>
        Recovered.Add((restored, waiting, saveBlocked));
}

// A stored cell reads "r{row}c{column}", and each change plans one statement named for its kind.
internal sealed class FakeTableEditor : ITableEditor
{
    public EditLock? Lock { get; set; }

    public TableName? Table { get; set; } = new(null, "Artist");

    public EditLock? PageLock { get; set; }

    // Artist's key is filled by the server, so a new row leaves it as Default, and its name takes any text.
    public IReadOnlyList<EditColumn> Columns { get; set; } =
    [
        new(
            "ArtistId",
            Editable: false,
            EditableInNewRow: false,
            CellEdit.ServerDefault.Instance,
            Nullable: false,
            PrimaryKey: true,
            TakesEmpty: false,
            TakesDefault: false),
        new(
            "Name",
            Editable: true,
            EditableInNewRow: true,
            CellEdit.Null.Instance,
            Nullable: true,
            PrimaryKey: false,
            TakesEmpty: true,
            TakesDefault: false),
    ];

    public Func<long, int, EditStart> Start { get; set; } = (row, column) => new EditStart.Editable(Stored(row, column), IsNull: false);

    // Any cell's stored value with its kind, the key's too, which names a row in the session file.
    public Func<long, int, StoredValue> Values { get; set; } =
        (row, column) => new StoredValue(column == 0 ? ValueKind.Integer : ValueKind.Text, Stored(row, column));

    public Func<int, CellEdit, bool, CoreError?> Checker { get; set; } = (_, _, _) => null;

    public SaveGate Verdict { get; set; } = SaveGate.Run;

    public Func<RowSaveOutcome> Outcome { get; set; } = () => new RowSaveOutcome.Saved(1);

    public Gate? Saving { get; set; }

    public CoreError? PlanFailure { get; set; }

    // The core leaves out cells edited back to their value, so a plan can be empty with changes pending.
    public bool PlansNothing { get; set; }

    // The data rows the page shows; a row at or past it is a new row this fake tracks by its place after them.
    public long DataRows { get; set; } = 3;

    // A spy over the core editor's surface: records the edits it is told by place (the real tracker's PK keying,
    // undo, touch order and no-change dropping are the core's, tested in core::edits and the ffi tests), and answers
    // the overlay, preview and save the test configures.
    private readonly Dictionary<(long Row, int Column), CellEdit> _cells = [];
    private readonly HashSet<long> _deleted = [];
    private readonly List<Dictionary<int, CellEdit>> _drafts = [];
    private bool _outcomeUnknown;

    // Each save asked of the core, with the answer it was given and whether Safe Mode's question was answered.
    public List<FakeSave> Saves { get; } = [];

    // Each preview the save flow asked for.
    public List<SavePreview> Previews { get; } = [];

    public int Disposals { get; private set; }

    public static string Stored(long row, int column) => string.Create(CultureInfo.InvariantCulture, $"r{row}c{column}");

    public EditLock? LockFor(ResultSet? rows) => PageLock;

    public EditStart GetEditStart(ResultSet? rows, long row, int column) => Start(row, column);

    public Func<long, bool> Copies { get; set; } = _ => true;

    // Why a data row's key cannot be read back exactly, which refuses every row picked with it, as the core does.
    public Func<long, CoreError?> KeyFailure { get; set; } = _ => null;

    public bool CopiesExactly(ResultSet? rows, long row) => Copies(row);

    public IReadOnlyList<StoredValue> GetStoredValues(ResultSet? rows, int column, long firstRow, int rowCount) =>
        [.. Enumerable.Range(0, rowCount).Select(row => Values(firstRow + row, column))];

    public CoreError? Check(int column, CellEdit edit, bool newRow) => Checker(column, edit, newRow);

    public EditSummary SetCell(ResultSet? rows, long row, int column, CellEdit edit)
    {
        var newRow = row >= DataRows;
        if (Checker(column, edit, newRow) is { } failure)
        {
            throw new TableProException(failure);
        }

        if (newRow)
        {
            var index = (int)(row - DataRows);
            if (index >= 0 && index < _drafts.Count)
            {
                _drafts[index][column] = edit;
            }
        }
        else if (edit is CellEdit.Text text && text.Value == Stored(row, column))
        {
            // An edit back to the stored value is no change, as the core tracker drops it.
            _cells.Remove((row, column));
        }
        else
        {
            _cells[(row, column)] = edit;
        }

        return Summary();
    }

    public EditSummary InsertRow()
    {
        _drafts.Add(NewDraft());
        return Summary();
    }

    public EditSummary DuplicateRows(ResultSet? rows, IReadOnlyList<long> places)
    {
        CheckKeys(places);
        if (places.Any(place => place < DataRows && !Copies(place)))
        {
            throw new TableProException(new CoreError("edit.not_copyable", ["edit.not_copyable"], "not copyable", null, null));
        }

        foreach (var place in places.Distinct().OrderBy(place => place))
        {
            var draft = NewDraft();
            for (var column = 0; column < Columns.Count; column++)
            {
                if (!Columns[column].PrimaryKey && Columns[column].EditableInNewRow)
                {
                    draft[column] = new CellEdit.Text(Stored(place, column));
                }
            }

            _drafts.Add(draft);
        }

        return Summary();
    }

    private void CheckKeys(IReadOnlyList<long> places)
    {
        if (places.Where(place => place < DataRows).Select(KeyFailure).FirstOrDefault(failure => failure is not null) is { } failure)
        {
            throw new TableProException(failure);
        }
    }

    // A new row starts as each column's NewRow value, as the core editor makes it.
    private Dictionary<int, CellEdit> NewDraft() =>
        Enumerable.Range(0, Columns.Count).ToDictionary(column => column, column => Columns[column].NewRow);

    public EditSummary DeleteRows(ResultSet? rows, IReadOnlyList<long> places)
    {
        CheckKeys(places);
        foreach (var place in places)
        {
            if (place >= DataRows)
            {
                var index = (int)(place - DataRows);
                if (index >= 0 && index < _drafts.Count)
                {
                    _drafts.RemoveAt(index);
                }
            }
            else
            {
                _deleted.Add(place);
                _cells.Keys.Where(key => key.Row == place).ToList().ForEach(key => _cells.Remove(key));
            }
        }

        return Summary();
    }

    public EditSummary RestoreRows(ResultSet? rows, IReadOnlyList<long> places)
    {
        foreach (var place in places)
        {
            _deleted.Remove(place);
        }

        return Summary();
    }

    public EditSummary Undo() => Summary();

    public EditSummary Redo() => Summary();

    public EditSummary Discard()
    {
        _cells.Clear();
        _deleted.Clear();
        _drafts.Clear();
        _outcomeUnknown = false;
        return Summary();
    }

    public EditSummary Pending => Summary();

    public PendingOverlay Overlay(ResultSet? rows)
    {
        var cells = _cells
            .Select(pair => new OverlayCell(pair.Key.Row, pair.Key.Column, Mark(pair.Value)))
            .ToList();
        var modified = _cells.Keys.Select(key => key.Row).Distinct().ToList();
        var drafts = _drafts
            .Select(draft => (IReadOnlyList<TablePro.Interop.PendingCell>)[.. Columns.Select((_, column) =>
                Mark(draft.GetValueOrDefault(column) ?? CellEdit.ServerDefault.Instance))])
            .ToList();
        return new PendingOverlay(cells, modified, [.. _deleted], drafts);
    }

    // How much was asked of a pending binary value each time, which a view that shows its start keeps small.
    public List<long> PendingBytesAsked { get; } = [];

    // What happens as a pending binary value is read, such as a save that lands just before.
    public Action BeforePendingBytes { get; set; } = () => { };

    public CellBytes? GetPendingBytes(ResultSet? rows, long row, int column, long maxBytes)
    {
        BeforePendingBytes();
        PendingBytesAsked.Add(maxBytes);
        var edit = row < DataRows
            ? _cells.GetValueOrDefault((row, column))
            : _drafts.ElementAtOrDefault((int)(row - DataRows))?.GetValueOrDefault(column);
        return edit is CellEdit.Bytes { Value: var bytes }
            ? new CellBytes(bytes[..(int)Math.Min(bytes.Length, maxBytes)], bytes.Length)
            : null;
    }

    public SavePreview Preview()
    {
        if (PlanFailure is { } failure)
        {
            throw new TableProException(failure);
        }

        var statements = new List<PlannedStatement>();
        if (!PlansNothing)
        {
            statements.AddRange(_cells.Keys.Select(key => key.Row).Distinct().OrderBy(row => row)
                .Select(_ => new PlannedStatement("UPDATE", [])));
            statements.AddRange(_deleted.OrderBy(row => row).Select(_ => new PlannedStatement("DELETE", [])));
            statements.AddRange(_drafts.Select(_ => new PlannedStatement("INSERT", [])));
        }

        var preview = new SavePreview(statements, Verdict, _deleted.Count, statements.Count == 0);
        Previews.Add(preview);
        return preview;
    }

    public async Task<RowSaveOutcome> SaveAsync(ResultSet? rows, bool confirmed, CancellationToken cancellationToken)
    {
        var record = new FakeSave(confirmed);
        Saves.Add(record);
        if (Saving is { } wait)
        {
            await wait.PassAsync(cancellationToken);
        }

        var outcome = Outcome();
        switch (outcome)
        {
            case RowSaveOutcome.Saved:
                _cells.Clear();
                _deleted.Clear();
                _drafts.Clear();
                break;
            case RowSaveOutcome.Unknown:
                _outcomeUnknown = true;
                break;
        }

        return outcome;
    }

    public bool CopiesInserts { get; set; } = true;

    // Each copy asked of the core: the format (null for INSERT and IN), the places and the columns.
    public List<(GridCopyFormat? Format, long[] Places, int[] Columns)> CopiesAsked { get; } = [];

    public GridCopy Copy(ResultSet? rows, IReadOnlyList<long> places, IReadOnlyList<int> columns, GridCopyFormat format)
    {
        CopiesAsked.Add((format, [.. places], [.. columns]));
        return new GridCopy(format.ToString(), "{\"rows\":[]}", null, places.Count, 0);
    }

    public GridCopy CopyAsInsert(ResultSet? rows, IReadOnlyList<long> places, IReadOnlyList<int> columns)
    {
        CopiesAsked.Add((null, [.. places], [.. columns]));
        return new GridCopy("INSERT", null, "application/sql", places.Count, 0);
    }

    public GridCopy CopyInClause(ResultSet? rows, IReadOnlyList<long> places, int column)
    {
        CopiesAsked.Add((null, [.. places], [column]));
        return new GridCopy("IN", null, "application/sql", places.Count, 0);
    }

    // What the next paste reads, whatever the clipboard held.
    public Func<PasteSource, IReadOnlyList<int>, bool, PasteRead> Pastes { get; set; } = (_, _, _) => PasteRead.Empty.Instance;

    public List<(PasteSource Source, int[] InOrder, bool AtCell)> PasteReads { get; } = [];

    public PasteRead ReadPaste(PasteSource source, IReadOnlyList<int> inOrder, bool atCell)
    {
        PasteReads.Add((source, [.. inOrder], atCell));
        return Pastes(source, inOrder, atCell);
    }

    // Each pasted row a new row holding its name in the name column, as the core inserts them.
    public EditSummary InsertPasted(IPastedRows rows)
    {
        if (rows is not FakePastedRows pasted || pasted.Inserted)
        {
            throw new TableProException(new CoreError("edit.paste_changed", ["edit.paste_changed"], "changed", null, null));
        }

        pasted.Inserted = true;
        foreach (var name in pasted.Names)
        {
            var draft = NewDraft();
            draft[1] = new CellEdit.Text(name);
            _drafts.Add(draft);
        }

        return Summary();
    }

    public void Dispose() => Disposals++;

    private EditSummary Summary()
    {
        var count = _cells.Count + _deleted.Count + _drafts.Count;
        return new EditSummary(count, _drafts.Count, count > 0, false, false, _outcomeUnknown, false);
    }

    private static TablePro.Interop.PendingCell Mark(CellEdit edit) => edit switch
    {
        CellEdit.Text text => new TablePro.Interop.PendingCell(TablePro.Interop.PendingKind.Value, text.Value),
        CellEdit.Float number =>
            new TablePro.Interop.PendingCell(TablePro.Interop.PendingKind.Value, number.Value, Float: true),
        CellEdit.Stored stored => new TablePro.Interop.PendingCell(
            TablePro.Interop.PendingKind.Value, stored.Value, Storage: stored.Storage),
        CellEdit.Toggle flag => new TablePro.Interop.PendingCell(
            TablePro.Interop.PendingKind.Value, flag.Value ? "true" : "false", Toggle: true),
        CellEdit.Bytes binary => new TablePro.Interop.PendingCell(
            TablePro.Interop.PendingKind.Value,
            "0x" + Convert.ToHexStringLower(binary.Value.Span[..Math.Min(binary.Value.Length, 64)]),
            ByteLength: binary.Value.Length),
        CellEdit.Null => new TablePro.Interop.PendingCell(TablePro.Interop.PendingKind.Null, string.Empty),
        _ => new TablePro.Interop.PendingCell(TablePro.Interop.PendingKind.Default, string.Empty),
    };
}

// Rows a paste read, each one name; the core's reading is tested in core::import and the ffi tests.
internal sealed class FakePastedRows(params string[] names) : IPastedRows
{
    public IReadOnlyList<string> Names => names;

    public long Count => names.Length;

    public long Skipped { get; init; }

    public bool AsksFirst { get; init; }

    public bool Inserted { get; set; }

    public bool Disposed { get; private set; }

    public void Dispose() => Disposed = true;
}

// One save asked of the core editor, with whether Safe Mode's question was answered.
internal sealed class FakeSave(bool confirmed)
{
    public bool Confirmed => confirmed;

    // Kept for tests that counted a save's runs; one SaveAsync is one run.
    public int Runs { get; } = 1;
}

// A query tab's result view, which answers each question as the test set it and keeps what it was asked.
internal sealed class FakeResultEditView : IResultEditView
{
    public List<string> Shown { get; } = [];

    public List<ResultReplacement> ReplacesAsked { get; } = [];

    public List<int> DeletesAsked { get; } = [];

    public List<IReadOnlyList<PlannedStatement>> SavesAsked { get; } = [];

    public List<(IReadOnlyList<PlannedStatement> Statements, CoreError? Failure)> Previews { get; } = [];

    public List<(CoreError Failure, bool Incomplete)> Failures { get; } = [];

    public List<EditRefusal> Refusals { get; } = [];

    public List<int> Focused { get; } = [];

    public bool HasOpenEdit { get; set; }

    public bool CommitsOpenEdit { get; set; } = true;

    // What keeping the open editor's text does, as the grid raises CellEditCommitting.
    public Action? OnCommit { get; set; }

    public SaveBeforeClose ReplaceAnswer { get; set; } = SaveBeforeClose.DontSave;

    // The table each question before a replacement named, and whether it offered Save.
    public List<(string Table, bool OffersSave)> ReplacesNamed { get; } = [];

    public bool Discards { get; set; } = true;

    public SaveBeforeClose CloseAnswer { get; set; } = SaveBeforeClose.Save;

    public bool? OffersSave { get; private set; }

    public int ClosesAsked { get; private set; }

    public bool ConfirmsDelete { get; set; } = true;

    public bool ConfirmsSave { get; set; } = true;

    public bool ConfirmsPaste { get; set; } = true;

    public List<long> PastesAsked { get; } = [];

    public Task<bool> ConfirmPasteAsync(long rows)
    {
        PastesAsked.Add(rows);
        return Task.FromResult(ConfirmsPaste);
    }

    public int EditsShown { get; private set; }

    public void ShowEdits() => EditsShown++;

    public void ShowSaving(bool saving) => Shown.Add(saving ? "saving" : "saved");

    public void ShowEditRefusal(EditRefusal refusal) => Refusals.Add(refusal);

    public void ShowSaveCancelled() => Shown.Add("save cancelled");

    public void DiscardOpenEdit() => HasOpenEdit = false;

    public bool CommitOpenEdit()
    {
        if (!CommitsOpenEdit || !HasOpenEdit)
        {
            return CommitsOpenEdit;
        }

        HasOpenEdit = false;
        OnCommit?.Invoke();
        return true;
    }

    public void FocusRow(int row) => Focused.Add(row);

    public Task<SaveBeforeClose> AskSaveBeforeReplaceAsync(ResultReplacement reason, string table, bool offerSave)
    {
        ReplacesAsked.Add(reason);
        ReplacesNamed.Add((table, offerSave));
        return Task.FromResult(ReplaceAnswer);
    }

    public Task<bool> ConfirmDiscardAsync() => Task.FromResult(Discards);

    public Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave)
    {
        ClosesAsked++;
        OffersSave = offerSave;
        return Task.FromResult(CloseAnswer);
    }

    // What happens while the question is up, as a close from elsewhere.
    public Action? OnDeleteAsked { get; set; }

    public Task<bool> ConfirmDeleteAsync(string table, int rows)
    {
        DeletesAsked.Add(rows);
        OnDeleteAsked?.Invoke();
        return Task.FromResult(ConfirmsDelete);
    }

    public Task<bool> ConfirmSaveAsync(string connection, IReadOnlyList<PlannedStatement> statements)
    {
        SavesAsked.Add(statements);
        return Task.FromResult(ConfirmsSave);
    }

    public Task ShowPreviewAsync(IReadOnlyList<PlannedStatement> statements, CoreError? failure)
    {
        Previews.Add((statements, failure));
        return Task.CompletedTask;
    }

    public Task ShowSaveFailedAsync(CoreError failure, bool incomplete)
    {
        Failures.Add((failure, incomplete));
        return Task.CompletedTask;
    }
}

internal static class Errors
{
    public static CoreError Of(string code, SecretKind? secret = null, HostKeyFailure? hostKey = null) =>
        new(code, [code], code, null, null, secret, hostKey);

    // An encrypted file opened with no key, then with a wrong one.
    public static CoreError FileKeyRequired(string path) => FileKey("driver.file_key_required", path);

    public static CoreError FileKeyRefused(string path) => FileKey("driver.file_key_refused", path);

    private static CoreError FileKey(string code, string path) => new(code, [code], code, null, path);
}

internal sealed class FakeScriptRun(IReadOnlyList<ScriptEvent> events) : ITabScriptRun
{
    // Waited at before the last event, as a run waits for the server.
    public Gate? Reading { get; set; }

    public int Cancels { get; private set; }

    public int Disposals { get; private set; }

    public List<int> Released { get; } = [];

    public static ScriptEvent.Batch Batch(int index, BatchVerdict verdict, params ScriptEntry[] entries) =>
        new(index, entries, verdict, TransactionState.Idle, Lost: false, TimeSpan.FromMilliseconds(5));

    public static ScriptEvent.Finished Finished(TransactionState transaction = TransactionState.Idle) =>
        new(transaction, Lost: false, LossTold: false);

    public static ScriptEntry.ResultSet Rows(int setIndex, long rows) =>
        new(setIndex, rows, null, Truncation.Complete, null, null);

    public static FakeScriptRun Commands(int batches) => new(
    [
        .. Enumerable.Range(0, batches).Select(index => Batch(index, BatchVerdict.Completed, new ScriptEntry.Command(1))),
        Finished(),
    ]);

    public async IAsyncEnumerable<ScriptEvent> ReadEventsAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        for (var index = 0; index < events.Count; index++)
        {
            if (index == events.Count - 1 && Reading is { } reading)
            {
                await reading.PassAsync(cancellationToken);
            }

            yield return events[index];
        }
    }

    // A fake run's sets live in no core.
    public ResultSet? GetResultSet(int setIndex) => null;

    public void ReleaseSet(int setIndex) => Released.Add(setIndex);

    public void Cancel() => Cancels++;

    public void Dispose() => Disposals++;
}
