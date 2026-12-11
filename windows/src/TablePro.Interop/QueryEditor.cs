using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// An editor tab's own connection. One statement runs at a time.
public sealed class QueryEditor : IAsyncDisposable
{
    private readonly Native.QueryEditor _editor;

    internal QueryEditor(Native.QueryEditor editor)
    {
        _editor = editor;
    }

    // Returns at once. The token stops the statement on the engine, and the run then ends Cancelled.
    public QueryRun Run(string sql, QueryOptions? options = null, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(sql);
        var settings = Mapping.Settings(options ?? new QueryOptions());
        var wake = new RunWake();
        return new QueryRun(_editor.Run(sql, settings, wake), wake, cancellationToken);
    }

    // The plan the engine's EXPLAIN variant variantId makes of statement, which may run it (ExplainVariant.RunsStatement).
    // Returns at once, as Run does; the plan's text comes as the run's result sets. A variant the engine does not offer
    // ends the run failed with unsupported.query_plan.
    public QueryRun Explain(
        string variantId,
        string statement,
        QueryOptions? options = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(variantId);
        ArgumentNullException.ThrowIfNull(statement);
        var settings = Mapping.Settings(options ?? new QueryOptions());
        var wake = new RunWake();
        return new QueryRun(_editor.Explain(variantId, statement, settings, wake), wake, cancellationToken);
    }

    // Sends each batch in turn and returns at once; the run's row limit and its byte limit hold across every batch.
    // The token stops the batch on the engine, and the batches after it are not sent.
    public ScriptRun RunScript(
        IReadOnlyList<ScriptBatch> batches,
        BatchErrorPolicy policy,
        QueryOptions? options = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(batches);
        var settings = Mapping.Settings(options ?? new QueryOptions());
        var wake = new RunWake();
        var natives = batches.Select(Mapping.ScriptBatch).ToArray();
        return new ScriptRun(_editor.RunScript(natives, Mapping.Policy(policy), settings, wake), wake, cancellationToken);
    }

    // An engine that binds a connection's database when it connects refuses it.
    public Task UseDatabaseAsync(string database, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(database);
        return CoreCall.RunAsync(token => _editor.UseDatabase(database, token), cancellationToken);
    }

    // Where an unqualified name resolves now, as the server last said, a typed USE included; null where not followed.
    public string? Database => _editor.Database();

    // The connection is gone, and is never opened again by itself since its transaction would not come back with it.
    public bool IsLost => _editor.IsLost();

    // Ends any transaction the connection holds.
    public async ValueTask DisposeAsync()
    {
        try
        {
            await CoreCall.RunAsync(() => _editor.Close()).ConfigureAwait(false);
        }
        finally
        {
            _editor.Dispose();
        }
    }
}
