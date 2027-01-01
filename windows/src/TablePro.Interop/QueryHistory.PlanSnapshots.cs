using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public abstract record PlanVariantKey
{
    private PlanVariantKey()
    {
    }

    public sealed record Declared(string Id) : PlanVariantKey;

    public sealed record Typed(string Preamble) : PlanVariantKey;

    public sealed record Driver : PlanVariantKey
    {
        public static Driver Instance { get; } = new();
    }
}

public sealed record PlanSnapshotCapture(
    string SubjectSql,
    string DatabaseName,
    string? SchemaName,
    PlanVariantKey VariantKey,
    string Format,
    string RawPlan,
    TimeSpan ExecutionTime,
    DateTimeOffset CapturedAt,
    long? HistoryId = null);

public sealed record PlanSnapshotQuery(
    string SubjectSql,
    string DatabaseName,
    string? SchemaName,
    PlanVariantKey VariantKey,
    string Format,
    string? ExcludingId = null);

public sealed record PlanSnapshotSummary(
    string Id,
    string SubjectSql,
    TimeSpan ExecutionTime,
    DateTimeOffset CapturedAt,
    bool IsPinned,
    long ByteCount);

public sealed partial class QueryHistory
{
    // Saves one EXPLAIN snapshot beside query history. Returns null when skipped for size (> 2 MB).
    public async Task<string?> RecordPlanSnapshotAsync(
        DatabaseSession session,
        PlanSnapshotCapture snapshot,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(snapshot);
        cancellationToken.ThrowIfCancellationRequested();
        var arg = new Native.PlanSnapshotArg(
            snapshot.SubjectSql,
            snapshot.DatabaseName,
            snapshot.SchemaName,
            VariantKey(snapshot.VariantKey),
            snapshot.Format,
            snapshot.RawPlan,
            ToMicroseconds(snapshot.ExecutionTime),
            snapshot.CapturedAt.ToUnixTimeMilliseconds(),
            snapshot.HistoryId);
        return await CoreCall.RunAsync(() => _store.RecordPlanSnapshot(session.Handle, arg)).ConfigureAwait(false);
    }

    public async Task<IReadOnlyList<PlanSnapshotSummary>> GetPlanSnapshotsAsync(
        DatabaseSession session,
        PlanSnapshotQuery query,
        int limit = 50,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(query);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(limit);
        cancellationToken.ThrowIfCancellationRequested();
        var arg = new Native.PlanSnapshotQueryArg(
            query.SubjectSql,
            query.DatabaseName,
            query.SchemaName,
            VariantKey(query.VariantKey),
            query.Format,
            query.ExcludingId);
        var rows = await CoreCall.RunAsync(() => _store.PlanSnapshots(session.Handle, arg, (uint)limit))
            .ConfigureAwait(false);
        return [.. rows.Select(Summary)];
    }

    public async Task<string?> GetPlanSnapshotRawTextAsync(
        string id,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(id);
        cancellationToken.ThrowIfCancellationRequested();
        return await CoreCall.RunAsync(() => _store.PlanSnapshotRawText(id)).ConfigureAwait(false);
    }

    public async Task<bool> SetPlanSnapshotPinnedAsync(
        string id,
        bool pinned,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(id);
        cancellationToken.ThrowIfCancellationRequested();
        return await CoreCall.RunAsync(() => _store.SetPlanSnapshotPinned(id, pinned)).ConfigureAwait(false);
    }

    private static Native.PlanVariantKeyArg VariantKey(PlanVariantKey key) => key switch
    {
        PlanVariantKey.Declared declared => new Native.PlanVariantKeyArg.Declared(declared.Id),
        PlanVariantKey.Typed typed => new Native.PlanVariantKeyArg.Typed(typed.Preamble),
        _ => new Native.PlanVariantKeyArg.Driver(),
    };

    private static PlanSnapshotSummary Summary(Native.PlanSnapshotSummaryInfo info) => new(
        info.Id,
        info.SubjectSql,
        TimeSpan.FromTicks(checked(info.ExecutionTimeUs * 10)),
        DateTimeOffset.FromUnixTimeMilliseconds(info.CapturedAtMs),
        info.IsPinned,
        checked((long)info.ByteCount));

    private static long ToMicroseconds(TimeSpan duration) => Math.Max(0, duration.Ticks / 10);
}
