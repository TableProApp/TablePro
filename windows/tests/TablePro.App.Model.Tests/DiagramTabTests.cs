using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class DiagramTabTests
{
    private readonly DiagramSession _session = new();
    private readonly FakeDiagramView _view = new();
    private readonly DiagramTab _tab;

    public DiagramTabTests()
    {
        _tab = new DiagramTab(_session, _view, "sales", "sales · ER diagram");
    }

    [Fact]
    public void ADiagramTabNamesItsSchemaAndHasNothingToSave()
    {
        Assert.Equal(TabKind.Diagram, _tab.Kind);
        Assert.Equal("sales", _tab.Schema);
        Assert.Equal(TransactionState.Idle, _tab.Transaction);
        Assert.False(_tab.HasUnsavedChanges);
        Assert.Null(_tab.Diagram);

        var snapshot = _tab.Snapshot();

        Assert.Equal(TabKind.Diagram, snapshot.Kind);
        Assert.Equal("sales", snapshot.Schema);
        Assert.Equal("sales · ER diagram", snapshot.Title);
        Assert.Null(snapshot.DiagramPlaces);
    }

    [Fact]
    public void AReopenedTabKeepsWhereTheTablesWere()
    {
        _tab.Places = new Dictionary<string, DiagramPoint> { ["orders"] = new(40, 80) };

        var snapshot = _tab.Snapshot();

        Assert.Equal(new DiagramPoint(40, 80), snapshot.DiagramPlaces!["orders"]);
    }

    [Fact]
    public async Task StopEndsTheReadAndSaysSo()
    {
        var reading = new Gate();
        _session.Reading = reading;
        var loading = _tab.LoadAsync();
        await reading.Reached;
        var runningWhileRead = _tab.IsRunning;

        _tab.Stop();
        await loading;

        Assert.True(runningWhileRead);
        Assert.False(_tab.IsRunning);
        Assert.Equal<string>(["reading 0 of 0", "stopped"], _view.Shown);
        Assert.Equal("sales", Assert.Single(_session.Reads));
    }

    [Fact]
    public async Task AFailedReadSaysWhy()
    {
        _session.Failure = Errors.Of("operation.driver");

        await _tab.LoadAsync();

        Assert.Equal<string>(["reading 0 of 0", "failed operation.driver"], _view.Shown);
        Assert.False(_tab.IsRunning);
        Assert.Null(_tab.Diagram);
    }

    [Fact]
    public async Task ARefreshReplacesTheReadStillRunning()
    {
        var first = new Gate();
        _session.Reading = first;
        var loading = _tab.LoadAsync();
        await first.Reached;
        _session.Reading = null;
        _session.Failure = Errors.Of("operation.driver");

        await _tab.LoadAsync();
        await loading;

        Assert.Equal<string>(["reading 0 of 0", "reading 0 of 0", "failed operation.driver"], _view.Shown);
        Assert.Equal(2, _session.Reads.Count);
    }

    [Fact]
    public async Task CloseStopsTheReadAndLetsTheSessionGoOnce()
    {
        var reading = new Gate();
        _session.Reading = reading;
        var loading = _tab.LoadAsync();
        await reading.Reached;

        await Task.WhenAll(_tab.CloseAsync(), _tab.CloseAsync());
        await loading;
        await _tab.LoadAsync();

        Assert.Equal(1, _session.Releases);
        Assert.Equal<string>(["reading 0 of 0"], _view.Shown);
        Assert.Single(_session.Reads);
        Assert.True(await _tab.ConfirmCloseAsync(offerSave: true));
    }
}

internal sealed class FakeDiagramView : IDiagramTabView
{
    public List<string> Shown { get; } = [];

    public void ShowReading(DiagramReadProgress progress) => Shown.Add($"reading {progress.Done} of {progress.Total}");

    public void ShowDiagram(SchemaDiagram diagram) => Shown.Add("diagram");

    public void ShowStopped() => Shown.Add("stopped");

    public void ShowFailure(CoreError failure) => Shown.Add("failed " + failure.Code);
}

// A diagram tab only reads its diagram, so any other call fails the test.
internal sealed class DiagramSession : ITabSession
{
    public List<string?> Reads { get; } = [];

    public CoreError? Failure { get; set; }

    public Gate? Reading { get; set; }

    public int Releases { get; private set; }

    public string Name => "Shop";

    public string EngineId => "postgresql";

    public bool IsReadOnly => false;

    public bool SpeaksSql => true;

    public DatabaseLayout Layout => DatabaseLayout.WithSchemas;

    public string? Database => "shop";

    public ServerIdentity? Server => null;

    public async Task<SchemaDiagram> ReadDiagramAsync(
        string? schema,
        IProgress<DiagramReadProgress>? progress,
        CancellationToken cancellationToken)
    {
        Reads.Add(schema);
        if (Reading is { } reading)
        {
            await reading.PassAsync(cancellationToken);
        }

        throw new TableProException(Failure ?? Errors.Of("operation.cancelled"));
    }

    public ValueTask ReleaseAsync()
    {
        Releases++;
        return ValueTask.CompletedTask;
    }

    public GridCopy CopyInClause(ResultSet rows, IReadOnlyList<long> places, int column) =>
        throw new NotSupportedException();

    public Task<ObjectSource?> GetObjectDefinitionAsync(ObjectEntry entry, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<ITabEditor> OpenEditorAsync(string? database, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<IReadOnlyList<SchemaEntry>> GetDatabasesAsync(CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<TablePageRead> ReadTablePageAsync(
        TableName table,
        ColumnSort? sort,
        TableFilter? filter,
        long limit,
        long offset,
        IPageResume? continuation,
        CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<long> CountRowsAsync(TableName table, TableFilter? filter, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<RowEstimate?> EstimateRowsAsync(TableName table, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<FilterChoices> GetFilterChoicesAsync(TableName table, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<TableInfo> GetTableInfoAsync(TableName table, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<TableStructure> GetStructureAsync(
        TableName table,
        ObjectKind kind,
        CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<ITableKeys> ReadTableKeysAsync(TableName table, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<ForeignKeyLookupResult> LookupForeignKeyAsync(
        ITableKeys keys,
        string column,
        string searchTerm,
        IReadOnlyList<string>? labelColumns,
        CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<ITableDesigner> OpenTableDesignerAsync(
        TableName? table,
        string? schema,
        CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<IReadOnlyList<ObjectEntry>> GetObjectsAsync(ObjectScope scope, CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public bool ChangesCatalog(string sql) => throw new NotSupportedException();

    public RunGate GateRun(string sql) => throw new NotSupportedException();

    public ScriptPlan PlanScript(string sql) => throw new NotSupportedException();

    public Range? StatementAt(string sql, int caret) => throw new NotSupportedException();

    public string? SortedQuery(string sql, IReadOnlyList<string> columns, int column, bool ascending) =>
        throw new NotSupportedException();

    public Task<ITableEditor> OpenTableEditorAsync(
        TableName table,
        bool refresh,
        CancellationToken cancellationToken) =>
        throw new NotSupportedException();

    public Task<ITableEditor> OpenResultEditorAsync(string sql, ResultSet? rows, CancellationToken cancellationToken) =>
        throw new NotSupportedException();
}
