using TablePro.Interop;

namespace TablePro.App.Model;

public enum ApprovalFailureKind
{
    // A pull changed the record after the page showed it, so its new version shows instead.
    ChangedAgain,

    // Approve all left the records a pull changed meanwhile, and approved the rest.
    SomeChangedAgain,

    SaveFailed,
}

// Record is null for a failure of Approve all, which the page shows apart from any one record.
public sealed record ApprovalFailure(SyncRecord? Record, ApprovalFailureKind Kind);

// What pulled changes wait for the person on this PC, whichever scope pulled them, as the macOS app's
// SyncApprovalsModel reads them (docs/decisions/0046-reviewing-changes-that-wait-for-approval.md). The count is the
// status's own, so the Sync section and the page say the same; the list is read only while something waits.
// Everything runs on the UI thread, and Changed is raised there.
public sealed class SyncApprovals
{
    private readonly Func<ISyncApprovals?> _engine;
    private readonly Action _decided;
    private readonly Action<string, CoreError>? _note;
    private readonly HashSet<SyncRecord> _deciding = [];
    // The service the list on the page came from: a decision goes there or nowhere, since a digest names no account.
    private ISyncApprovals? _shownFrom;
    // Each read and each decision takes the next one, so a read that began before a decision changes nothing after it.
    private int _generation;

    // Decided runs after each decision, since an approval writes the stores the app reads back.
    public SyncApprovals(Func<ISyncApprovals?> engine, Action decided, Action<string, CoreError>? note = null)
    {
        ArgumentNullException.ThrowIfNull(engine);
        ArgumentNullException.ThrowIfNull(decided);
        _engine = engine;
        _decided = decided;
        _note = note;
    }

    public event EventHandler? Changed;

    public int Waiting { get; private set; }

    public IReadOnlyList<RecordApproval> Records { get; private set; } = [];

    // The list matches the count only after a read that succeeded; until then the page says it is loading, or that the
    // read failed, never that nothing waits.
    public bool HasRead { get; private set; }

    public bool ReadFailed { get; private set; }

    // The records a decision is out for; every action waits while it is not empty.
    public IReadOnlyCollection<SyncRecord> Deciding => _deciding;

    public bool IsDeciding => _deciding.Count > 0;

    public ApprovalFailure? Failure { get; private set; }

    // The count shows at once, before the list is read. A failed read keeps what is shown and says so.
    public async Task RefreshAsync()
    {
        var started = ++_generation;
        if (_engine() is not { } engine)
        {
            Show(null, 0, []);
            return;
        }

        var count = engine.Status.WaitingApprovals;
        if (count <= 0)
        {
            Show(engine, 0, []);
            return;
        }

        Waiting = count;
        if (Records.Count == 0)
        {
            HasRead = false;
        }

        Changed?.Invoke(this, EventArgs.Empty);
        IReadOnlyList<RecordApproval> read;
        try
        {
            read = await engine.GetApprovalsAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
        {
            if (exception is TableProException failed)
            {
                _note?.Invoke("approvals", failed.Error);
            }

            if (started == _generation)
            {
                ReadFailed = true;
                Changed?.Invoke(this, EventArgs.Empty);
            }

            return;
        }

        if (started == _generation)
        {
            Show(engine, count, read);
        }
    }

    // Record is the copy the page showed: its digest makes the core refuse values a pull changed after that.
    public async Task DecideAsync(RecordApproval record, bool approve)
    {
        ArgumentNullException.ThrowIfNull(record);
        if (IsDeciding || _shownFrom is not { } engine)
        {
            return;
        }

        _deciding.Add(record.Record);
        Failure = null;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            Failure = await SendAsync(engine, record, approve).ConfigureAwait(true) switch
            {
                Outcome.Changed => new ApprovalFailure(record.Record, ApprovalFailureKind.ChangedAgain),
                Outcome.Failed => new ApprovalFailure(record.Record, ApprovalFailureKind.SaveFailed),
                _ => null,
            };
            await SettleAsync().ConfigureAwait(true);
        }
        finally
        {
            Finish();
        }
    }

    // The records as the page showed them, one at a time in that order; a record a pull changed meanwhile is left.
    public async Task ApproveAllAsync(IReadOnlyList<RecordApproval> listed)
    {
        ArgumentNullException.ThrowIfNull(listed);
        if (IsDeciding || listed.Count == 0 || _shownFrom is not { } engine)
        {
            return;
        }

        foreach (var record in listed)
        {
            _deciding.Add(record.Record);
        }

        Failure = null;
        Changed?.Invoke(this, EventArgs.Empty);
        var changed = false;
        try
        {
            foreach (var record in listed)
            {
                var outcome = await SendAsync(engine, record, approve: true).ConfigureAwait(true);
                if (outcome == Outcome.Stopped)
                {
                    break;
                }

                if (outcome == Outcome.Failed)
                {
                    Failure = new ApprovalFailure(null, ApprovalFailureKind.SaveFailed);
                    break;
                }

                changed |= outcome == Outcome.Changed;
                if (outcome == Outcome.Done)
                {
                    _deciding.Remove(record.Record);
                    Changed?.Invoke(this, EventArgs.Empty);
                }
            }

            if (Failure is null && changed)
            {
                Failure = new ApprovalFailure(null, ApprovalFailureKind.SomeChangedAgain);
            }

            await SettleAsync().ConfigureAwait(true);
        }
        finally
        {
            Finish();
        }
    }

    // The actions wait until the list is read again, so none is pressed on a record already decided.
    private void Finish()
    {
        _deciding.Clear();
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private enum Outcome
    {
        Done,
        Changed,
        Failed,

        // Another service holds sync now, so the list is read again from it.
        Stopped,
    }

    private async Task<Outcome> SendAsync(ISyncApprovals engine, RecordApproval record, bool approve)
    {
        if (!ReferenceEquals(_engine(), engine))
        {
            return Outcome.Stopped;
        }

        try
        {
            await engine.DecideRecordApprovalAsync(record, approve).ConfigureAwait(true);
            return Outcome.Done;
        }
        catch (TableProException exception) when (exception.Error.Code == "sync.unknown")
        {
            // Settled by a pull before the decision reached it.
            return Outcome.Done;
        }
        catch (TableProException exception) when (exception.Error.Code == "sync.changed")
        {
            return Outcome.Changed;
        }
        catch (TableProException exception)
        {
            _note?.Invoke("approval", exception.Error);
            return Outcome.Failed;
        }
        catch (ObjectDisposedException)
        {
            return Outcome.Failed;
        }
    }

    private async Task SettleAsync()
    {
        _decided();
        await RefreshAsync().ConfigureAwait(true);
    }

    private void Show(ISyncApprovals? engine, int count, IReadOnlyList<RecordApproval> read)
    {
        _shownFrom = engine;
        Waiting = count;
        Records = read;
        HasRead = true;
        ReadFailed = false;
        if (Failure?.Record is { } record && !read.Any(approval => approval.Record == record))
        {
            Failure = null;
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }
}
