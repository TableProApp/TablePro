using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed record PlanSnapshotCapture(
    string SubjectSql,
    string DatabaseName,
    string? SchemaName,
    string VariantId,
    string Format,
    string RawPlan,
    TimeSpan ExecutionTime,
    DateTimeOffset CapturedAt);

public sealed record PlanSnapshotQuery(
    string SubjectSql,
    string DatabaseName,
    string? SchemaName,
    string VariantId,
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
    // Null when the plan is kept out: the history would withhold its statement, its text can hold a secret, or it is
    // over 2 MB.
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
            snapshot.VariantId,
            snapshot.Format,
            snapshot.RawPlan,
            ToMicroseconds(snapshot.ExecutionTime),
            snapshot.CapturedAt.ToUnixTimeMilliseconds());
        return await CoreCall.RunAsync(() => _store.RecordPlanSnapshot(session.Handle, arg)).ConfigureAwait(false);
    }

    // The plans kept of the statement's shape, pinned first, then newest.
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
            query.VariantId,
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

    // For a connection deleted while its history stays. Deleting its history takes them along.
    public Task DeletePlansForConnectionAsync(Guid connectionId, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return CoreCall.RunAsync(() => _store.DeletePlansForConnection(connectionId.ToString()));
    }

    private static PlanSnapshotSummary Summary(Native.PlanSnapshotSummaryInfo info) => new(
        info.Id,
        info.SubjectSql,
        TimeSpan.FromTicks(checked(info.ExecutionTimeUs * 10)),
        DateTimeOffset.FromUnixTimeMilliseconds(info.CapturedAtMs),
        info.IsPinned,
        checked((long)info.ByteCount));

    private static long ToMicroseconds(TimeSpan duration) => Math.Max(0, duration.Ticks / 10);
}
