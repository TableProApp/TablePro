namespace TablePro.Interop;

// Field is a JSON Pointer into the record; Current and Pulled are JSON text, null where that side holds no value.
public sealed record FieldApproval(string Field, string? Current, string? Pulled, string Digest);

// A record whose pulled values wait (core ADR 0044). A new record lands once its values are approved.
public sealed record RecordApproval(
    SyncRecord Record,
    string? Name,
    bool NewRecord,
    string Digest,
    IReadOnlyList<FieldApproval> Fields);

public sealed partial class TableProSync
{
    // Team scopes' records only: a change in the personal scope applies on pull (core ADR 0114).
    public async Task<IReadOnlyList<RecordApproval>> GetApprovalsAsync() =>
        [.. (await CoreCall.RunAsync(() => _service.Approvals()).ConfigureAwait(false)).Select(Mapping.Approval)];

    // By the entry's digest: a pull that changed any value since answers sync.changed and decides nothing.
    public Task DecideRecordApprovalAsync(RecordApproval approval, bool approve)
    {
        ArgumentNullException.ThrowIfNull(approval);
        var record = Mapping.Record(approval.Record);
        return CoreCall.RunAsync(() => _service.DecideRecordApproval(record, approval.Digest, approve));
    }
}
