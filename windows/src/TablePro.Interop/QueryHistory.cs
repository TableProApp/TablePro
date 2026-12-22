using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// The store keeps ExecutedAt to the whole second. Database is the one the run went to, null for a file or a login that
// named none; it syncs with the run, so another device shows where it ran.
public sealed record HistoryRun(
    string Sql,
    DateTimeOffset ExecutedAt,
    TimeSpan? Duration,
    long? RowsAffected,
    HistoryOutcome Outcome,
    string? Database);

public abstract record HistoryOutcome
{
    private HistoryOutcome()
    {
    }

    public sealed record Succeeded : HistoryOutcome
    {
        public static Succeeded Instance { get; } = new();
    }

    public sealed record Failed(string Message) : HistoryOutcome;

    public sealed record Cancelled : HistoryOutcome
    {
        public static Cancelled Instance { get; } = new();
    }
}

// ConnectionId and Database are null for a run stored without one.
public sealed record HistoryEntry(
    long Id,
    string Sql,
    Guid? ConnectionId,
    string ConnectionName,
    string EngineId,
    DateTimeOffset ExecutedAt,
    TimeSpan? Duration,
    long? RowsAffected,
    HistoryOutcome Outcome,
    bool Pinned,
    string? Database);

// Key is the same for every run of the statement, so the palette's recent picks find it again. Head is what a search
// reads of a statement that may be a megabyte of script; GetStatementAsync reads it whole when it opens.
public sealed record PastQuery(
    long Id,
    string Key,
    Guid? ConnectionId,
    string ConnectionName,
    string? Database,
    DateTimeOffset ExecutedAt,
    string Name,
    string Head);

public enum HistoryExportFormat
{
    // Each run as it ran, under comments that say where and when.
    Sql,
    Csv,
}

// Next is null on the last page.
public sealed record HistoryPage(IReadOnlyList<HistoryEntry> Entries, HistoryCursor? Next);

// Only the core reads where a page ends, so a run recorded while the user scrolls shifts nothing.
public sealed record HistoryCursor
{
    internal HistoryCursor(Native.HistoryCursorArg position)
    {
        Position = position;
    }

    internal Native.HistoryCursorArg Position { get; }
}

// One store per core: every QueryHistory from TableProCore.OpenHistoryAsync reads and writes the same runs.
public sealed class QueryHistory : IDisposable
{
    private readonly Native.QueryHistoryStore _store;

    internal QueryHistory(Native.QueryHistoryStore store)
    {
        _store = store;
    }

    // Null when the engine withholds the statement, such as one that sets a password, or the session is offline.
    public async Task<long?> RecordAsync(
        DatabaseSession session,
        HistoryRun run,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(run);
        cancellationToken.ThrowIfCancellationRequested();
        var native = Run(run);
        return await CoreCall.RunAsync(() => _store.Record(session.Handle, native)).ConfigureAwait(false);
    }

    // Every word of text appears in the run, in any case. Pinned runs come first, then the newest. projectId keeps
    // the runs of the connections that project holds now; null, and an id no project holds, keep every run.
    public async Task<HistoryPage> SearchAsync(
        string text,
        Guid? connectionId,
        Guid? projectId,
        HistoryCursor? after,
        int limit,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(limit);
        cancellationToken.ThrowIfCancellationRequested();
        // A search only reads, so one the caller stopped waiting for is left to finish.
        var filter = new Native.HistoryFilterArg(
            text,
            connectionId is { } connection ? [connection.ToString()] : null,
            projectId?.ToString(),
            null,
            Native.HistoryStatusTag.Any,
            null,
            null);
        var page = await CoreCall.RunAsync(() => _store.Search(filter, after?.Position, checked((uint)limit)))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return new HistoryPage(
            [.. page.Entries.Select(Entry)],
            page.Next is { } next ? new HistoryCursor(next) : null);
    }

    // A null project, or one that holds no connection, reads every connection's.
    public async Task<IReadOnlyList<PastQuery>> PastQueriesAsync(
        Guid? connectionId,
        Guid? projectId,
        int limit,
        CancellationToken cancellationToken = default)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(limit);
        cancellationToken.ThrowIfCancellationRequested();
        // A read only, so one the caller stopped waiting for is left to finish.
        var found = await CoreCall.RunAsync(
                () => _store.PastQueries(connectionId?.ToString(), projectId?.ToString(), checked((uint)limit)))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return [.. found.Select(Past)];
    }

    // Null once the run left the history.
    public Task<string?> GetStatementAsync(long id, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return CoreCall.RunAsync(() => _store.Statement(id)).WaitAsync(cancellationToken);
    }

    public Task DeleteAsync(IReadOnlyList<long> ids, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(ids);
        cancellationToken.ThrowIfCancellationRequested();
        long[] native = [.. ids];
        return CoreCall.RunAsync(() => _store.Delete(native));
    }

    // Every run of one connection, pinned ones too, for a connection deleted with its history. Returns how many went.
    public async Task<long> DeleteForConnectionAsync(Guid connectionId, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        var removed = await CoreCall.RunAsync(() => _store.DeleteForConnection(connectionId.ToString()))
            .ConfigureAwait(false);
        return Mapping.Count(removed);
    }

    // Drops unpinned runs older than retentionDays (0 keeps every age), then the oldest past maxEntries (0 keeps the
    // store's own cap). Returns how many went.
    public async Task<long> PruneAsync(int retentionDays, int maxEntries, CancellationToken cancellationToken = default)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(retentionDays);
        ArgumentOutOfRangeException.ThrowIfNegative(maxEntries);
        cancellationToken.ThrowIfCancellationRequested();
        var removed = await CoreCall.RunAsync(() => _store.Prune(checked((uint)retentionDays), checked((uint)maxEntries)))
            .ConfigureAwait(false);
        return Mapping.Count(removed);
    }

    public Task ClearAsync(CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return CoreCall.RunAsync(() => _store.Clear());
    }

    // A pinned run comes first in every search and is never pruned.
    public Task SetPinnedAsync(long id, bool pinned) => CoreCall.RunAsync(() => _store.SetPinned(id, pinned));

    // The file at path appears only once whole.
    public Task ExportAsync(IReadOnlyList<long> ids, HistoryExportFormat format, string path)
    {
        ArgumentNullException.ThrowIfNull(ids);
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        long[] native = [.. ids];
        var tag = format == HistoryExportFormat.Csv ? Native.HistoryExportFormat.Csv : Native.HistoryExportFormat.Sql;
        return CoreCall.RunAsync(() => _store.Export(native, tag, path));
    }

    public void Dispose() => _store.Dispose();

    private static Native.HistoryRun Run(HistoryRun run) => new(
        run.Sql,
        run.ExecutedAt.ToUnixTimeMilliseconds(),
        run.Duration is { } duration ? checked((long)duration.TotalMicroseconds) : null,
        run.RowsAffected,
        Outcome(run.Outcome),
        new Native.HistoryRunDetails(run.Database, null, Native.HistorySourceTag.Editor, null, null, null, null));

    private static HistoryEntry Entry(Native.HistoryEntryInfo entry) => new(
        entry.Id,
        entry.Sql,
        Guid.TryParse(entry.ConnectionId, out var connectionId) ? connectionId : null,
        entry.ConnectionName,
        entry.DriverId,
        DateTimeOffset.FromUnixTimeMilliseconds(entry.ExecutedAtMs),
        entry.DurationUs is { } duration ? TimeSpan.FromMicroseconds(duration) : null,
        entry.RowsAffected,
        Outcome(entry.Outcome),
        entry.Pinned,
        entry.Details.Database);

    private static PastQuery Past(Native.PastQueryInfo past) => new(
        past.Id,
        past.Key,
        Guid.TryParse(past.ConnectionId, out var connectionId) ? connectionId : null,
        past.ConnectionName,
        past.Database,
        DateTimeOffset.FromUnixTimeMilliseconds(past.ExecutedAtMs),
        past.Name,
        past.Head);

    private static Native.HistoryOutcomeTag Outcome(HistoryOutcome outcome) => outcome switch
    {
        HistoryOutcome.Failed failed => new Native.HistoryOutcomeTag.Failed(failed.Message),
        HistoryOutcome.Cancelled => new Native.HistoryOutcomeTag.Cancelled(),
        _ => new Native.HistoryOutcomeTag.Succeeded(),
    };

    private static HistoryOutcome Outcome(Native.HistoryOutcomeTag outcome) => outcome switch
    {
        Native.HistoryOutcomeTag.Failed failed => new HistoryOutcome.Failed(failed.Message),
        Native.HistoryOutcomeTag.Cancelled => HistoryOutcome.Cancelled.Instance,
        _ => HistoryOutcome.Succeeded.Instance,
    };
}
