using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SyncApprovalsTests
{
    private readonly FakeApprovals _engine = new();
    private readonly List<string> _notes = [];
    private int _decided;

    private SyncApprovals Model(Func<ISyncApprovals?>? engine = null) =>
        new(engine ?? (() => _engine), () => _decided++, (what, error) => _notes.Add($"{what}: {error.Code}"));

    [Fact]
    public async Task TheCountComesFromTheStatusAndTheListIsReadWhileSomethingWaits()
    {
        _engine.Waiting(Approval("a"), Approval("b"));
        var model = Model();

        await model.RefreshAsync();

        Assert.Equal(2, model.Waiting);
        Assert.Equal(["a", "b"], model.Records.Select(record => record.Record.RecordId));
        Assert.True(model.HasRead);
        Assert.False(model.ReadFailed);
    }

    [Fact]
    public async Task NothingWaitingReadsNoList()
    {
        var model = Model();

        await model.RefreshAsync();

        Assert.Equal(0, model.Waiting);
        Assert.Empty(model.Records);
        Assert.True(model.HasRead);
        Assert.Equal(0, _engine.Reads);
    }

    [Fact]
    public async Task NoOpenServiceShowsNothingWaiting()
    {
        var model = Model(() => null);

        await model.RefreshAsync();

        Assert.Equal(0, model.Waiting);
        Assert.True(model.HasRead);
    }

    [Fact]
    public async Task AFailedReadKeepsWhatIsShownAndSaysSo()
    {
        _engine.Waiting(Approval("a"));
        var model = Model();
        await model.RefreshAsync();

        _engine.ReadFails = SyncErrors.Of("sync.network");
        await model.RefreshAsync();

        Assert.True(model.ReadFailed);
        Assert.Equal("a", Assert.Single(model.Records).Record.RecordId);
        Assert.Equal(["approvals: sync.network"], _notes);
    }

    [Fact]
    public async Task AFirstReadThatFailedNeverSaysNothingWaits()
    {
        _engine.Waiting(Approval("a"));
        _engine.ReadFails = SyncErrors.Of("sync.network");
        var model = Model();

        await model.RefreshAsync();

        Assert.Equal(1, model.Waiting);
        Assert.False(model.HasRead);
        Assert.True(model.ReadFailed);
    }

    [Fact]
    public async Task AReadADecisionOvertookChangesNothing()
    {
        var first = Approval("a");
        _engine.Waiting(first, Approval("b"));
        var model = Model();
        await model.RefreshAsync();
        var slow = new TaskCompletionSource<IReadOnlyList<RecordApproval>>();
        _engine.NextRead = slow.Task;
        var reading = model.RefreshAsync();

        await model.DecideAsync(first, approve: true);
        slow.SetResult([first, Approval("b")]);
        await reading;

        Assert.Equal("b", Assert.Single(model.Records).Record.RecordId);
    }

    [Fact]
    public async Task ADecisionSendsTheCopyShownThenReadsAgain()
    {
        var shown = Approval("a", digest: "d1");
        _engine.Waiting(shown);
        var model = Model();
        await model.RefreshAsync();

        await model.DecideAsync(shown, approve: false);

        Assert.Equal(["a d1 False"], _engine.Decisions);
        Assert.Equal(1, _decided);
        Assert.Empty(model.Records);
        Assert.Equal(0, model.Waiting);
        Assert.Null(model.Failure);
        Assert.False(model.IsDeciding);
    }

    [Fact]
    public async Task ARecordAPullChangedSaysToReviewItAgain()
    {
        var shown = Approval("a");
        _engine.Waiting(shown);
        _engine.Refusals["a"] = SyncErrors.Of("sync.changed");
        var model = Model();
        await model.RefreshAsync();

        await model.DecideAsync(shown, approve: true);

        Assert.Equal(new ApprovalFailure(shown.Record, ApprovalFailureKind.ChangedAgain), model.Failure);
        Assert.Empty(_notes);
    }

    [Fact]
    public async Task ARecordSettledBeforeTheDecisionReachedItCountsAsDone()
    {
        var shown = Approval("a");
        _engine.Waiting(shown);
        _engine.Refusals["a"] = SyncErrors.Of("sync.unknown");
        var model = Model();
        await model.RefreshAsync();

        await model.DecideAsync(shown, approve: true);

        Assert.Null(model.Failure);
    }

    [Fact]
    public async Task AChoiceThatWasNotSavedNamesTheRecordAndGoesToTheLog()
    {
        var shown = Approval("a");
        _engine.Waiting(shown);
        _engine.Refusals["a"] = SyncErrors.Of("sync.server");
        var model = Model();
        await model.RefreshAsync();

        await model.DecideAsync(shown, approve: true);

        Assert.Equal(new ApprovalFailure(shown.Record, ApprovalFailureKind.SaveFailed), model.Failure);
        Assert.Equal(["approval: sync.server"], _notes);
    }

    [Fact]
    public async Task AFailureOnARecordNoLongerListedClearsOnTheNextRead()
    {
        var shown = Approval("a");
        _engine.Waiting(shown, Approval("b"));
        _engine.Refusals["a"] = SyncErrors.Of("sync.server");
        var model = Model();
        await model.RefreshAsync();
        await model.DecideAsync(shown, approve: true);

        _engine.Waiting(Approval("b"));
        await model.RefreshAsync();

        Assert.Null(model.Failure);
    }

    [Fact]
    public async Task ApproveAllGoesInTheOrderShownAndLeavesTheRecordsAPullChanged()
    {
        var listed = new[] { Approval("a"), Approval("b"), Approval("c") };
        _engine.Waiting(listed);
        _engine.Refusals["b"] = SyncErrors.Of("sync.changed");
        var model = Model();
        await model.RefreshAsync();

        await model.ApproveAllAsync(listed);

        Assert.Equal(["a d True", "b d True", "c d True"], _engine.Decisions);
        Assert.Equal(new ApprovalFailure(null, ApprovalFailureKind.SomeChangedAgain), model.Failure);
        Assert.Equal("b", Assert.Single(model.Records).Record.RecordId);
        Assert.False(model.IsDeciding);
    }

    [Fact]
    public async Task ApproveAllOfAFirstPullLandsEveryConnectionAndProfileAndReloadsTheLibrary()
    {
        // What a Mac's library brings a new computer: connections and the profiles they sign in through.
        RecordApproval[] listed =
        [
            Approval("c1"), Approval("c2"), Approval("c3"), Approval("c4"),
            Approval("s1") with { Record = new SyncRecord("personal", "ssh_profile", "s1") },
            Approval("p1") with { Record = new SyncRecord("personal", "credential_profile", "p1") },
        ];
        _engine.Waiting(listed);
        var model = Model();
        await model.RefreshAsync();
        var waitingBefore = model.Waiting;

        await model.ApproveAllAsync(listed);

        Assert.Equal(6, waitingBefore);
        Assert.Equal(["c1", "c2", "c3", "c4", "s1", "p1"], _engine.Decisions.Select(decision => decision.Split(' ')[0]));
        Assert.Equal(1, _decided);
        Assert.Empty(model.Records);
        Assert.Equal(0, model.Waiting);
        Assert.Null(model.Failure);
    }

    [Fact]
    public async Task ApproveAllStopsAtAChoiceThatWasNotSaved()
    {
        var listed = new[] { Approval("a"), Approval("b"), Approval("c") };
        _engine.Waiting(listed);
        _engine.Refusals["b"] = SyncErrors.Of("sync.server");
        var model = Model();
        await model.RefreshAsync();

        await model.ApproveAllAsync(listed);

        Assert.Equal(["a d True", "b d True"], _engine.Decisions);
        Assert.Equal(new ApprovalFailure(null, ApprovalFailureKind.SaveFailed), model.Failure);
        Assert.Equal(["b", "c"], model.Records.Select(record => record.Record.RecordId));
    }

    [Fact]
    public async Task NoOtherActionStartsWhileADecisionIsOut()
    {
        var first = Approval("a");
        var second = Approval("b");
        _engine.Waiting(first, second);
        var model = Model();
        await model.RefreshAsync();
        var held = new TaskCompletionSource();
        _engine.NextDecision = held.Task;

        var deciding = model.DecideAsync(first, approve: true);
        var busy = model.IsDeciding && model.Deciding.Contains(first.Record);
        await model.DecideAsync(second, approve: true);
        await model.ApproveAllAsync([second]);
        held.SetResult();
        await deciding;

        Assert.True(busy);
        Assert.Equal(["a d True"], _engine.Decisions);
    }

    [Fact]
    public async Task ApproveAllStopsOnceAnotherServiceTakesOverAndSendsItNothing()
    {
        var listed = new[] { Approval("a"), Approval("b") };
        _engine.Waiting(listed);
        var next = new FakeApprovals();
        next.Waiting(Approval("a"), Approval("b"));
        ISyncApprovals current = _engine;
        var model = Model(() => current);
        await model.RefreshAsync();
        var held = new TaskCompletionSource();
        _engine.NextDecision = held.Task;

        var approving = model.ApproveAllAsync(listed);
        // Another sign-in opens its own service while the first decision is out.
        current = next;
        held.SetResult();
        await approving;

        Assert.Equal(["a d True"], _engine.Decisions);
        Assert.Empty(next.Decisions);
        Assert.False(model.IsDeciding);
    }

    [Fact]
    public async Task ADecisionGoesOnlyToTheServiceTheListWasReadFrom()
    {
        var shown = Approval("a");
        _engine.Waiting(shown);
        var next = new FakeApprovals();
        next.Waiting(Approval("a"));
        ISyncApprovals current = _engine;
        var model = Model(() => current);
        await model.RefreshAsync();

        current = next;
        await model.DecideAsync(shown, approve: true);

        Assert.Empty(_engine.Decisions);
        Assert.Empty(next.Decisions);
        Assert.Equal("a", Assert.Single(model.Records).Record.RecordId);
    }

    [Fact]
    public async Task AServiceClosedUnderADecisionSaysTheChoiceWasNotSaved()
    {
        var shown = Approval("a");
        _engine.Waiting(shown);
        var model = Model();
        await model.RefreshAsync();
        _engine.Disposed = true;

        await model.DecideAsync(shown, approve: true);

        Assert.Equal(new ApprovalFailure(shown.Record, ApprovalFailureKind.SaveFailed), model.Failure);
    }

    private static RecordApproval Approval(string id, string digest = "d", string scope = "personal") =>
        new(new SyncRecord(scope, "connection", id), "Connection " + id, false, digest, []);

    private sealed class FakeApprovals : ISyncApprovals
    {
        private List<RecordApproval> _listed = [];

        public SyncStatus Status => SyncStatus.Off with { WaitingApprovals = _listed.Count };

        public int Reads { get; private set; }

        public CoreError? ReadFails { get; set; }

        public Task<IReadOnlyList<RecordApproval>>? NextRead { get; set; }

        public Task? NextDecision { get; set; }

        public bool Disposed { get; set; }

        public Dictionary<string, CoreError> Refusals { get; } = new(StringComparer.Ordinal);

        public List<string> Decisions { get; } = [];

        public void Waiting(params RecordApproval[] records) => _listed = [.. records];

        public Task<IReadOnlyList<RecordApproval>> GetApprovalsAsync()
        {
            Reads++;
            if (NextRead is { } next)
            {
                NextRead = null;
                return next;
            }

            return ReadFails is { } error
                ? Task.FromException<IReadOnlyList<RecordApproval>>(new TableProException(error))
                : Task.FromResult<IReadOnlyList<RecordApproval>>([.. _listed]);
        }

        public async Task DecideRecordApprovalAsync(RecordApproval approval, bool approve)
        {
            ObjectDisposedException.ThrowIf(Disposed, this);
            Decisions.Add($"{approval.Record.RecordId} {approval.Digest} {approve}");
            if (NextDecision is { } held)
            {
                NextDecision = null;
                await held;
            }

            if (Refusals.TryGetValue(approval.Record.RecordId, out var refusal))
            {
                if (refusal.Code == "sync.unknown")
                {
                    _listed.RemoveAll(record => record.Record == approval.Record);
                }

                throw new TableProException(refusal);
            }

            _listed.RemoveAll(record => record.Record == approval.Record);
        }
    }
}
