using System.Runtime.CompilerServices;
using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum BatchErrorPolicy
{
    StopScript,
    ContinueNextBatch,
}

// Failed: the server refused it, or Safe Mode kept it back. Stopped: a cancel, a timeout or a lost connection.
public enum BatchVerdict
{
    Completed,
    Failed,
    Stopped,
}

// One unit a script sends: a statement, or a whole GO batch on SQL Server. ErrorBase is where it starts in the text
// planned, in characters, so a failure's ErrorChar counts from there. Refused: Safe Mode keeps it from the server.
public sealed record ScriptBatch(string Text, int Repeat = 1, long ErrorBase = 0, bool Refused = false);

// Start and End count UTF-16 units in the text planned.
public sealed record PlannedBatch(ScriptBatch Batch, int Start, int End);

public enum OpenConstruct
{
    StringLiteral,
    QuotedIdentifier,
    BlockComment,
    DollarQuoted,
}

// Start counts UTF-16 units where the construct opens. The text is still sent, so the server has the last word.
public sealed record ScriptWarning(OpenConstruct Construct, int Start);

// Policy is the engine's own: SQL Server goes on past a failed GO batch as sqlcmd does, every other engine stops.
public sealed record ScriptPlan(
    IReadOnlyList<PlannedBatch> Batches,
    BatchErrorPolicy Policy,
    IReadOnlyList<string> Confirm,
    bool Destructive,
    IReadOnlyList<ScriptWarning> Warnings);

// One line of a batch's log, in the order the server answered. Errors carry their code; the app words them.
public abstract record ScriptEntry
{
    private ScriptEntry()
    {
    }

    // RunLimit and SizeLimit: the run's own limits, where they cut this set short.
    public sealed record ResultSet(
        int SetIndex,
        long Retained,
        long? TotalRows,
        Truncation Truncation,
        long? RunLimit,
        long? SizeLimit) : ScriptEntry;

    public sealed record Command(long? RowsAffected) : ScriptEntry;

    public sealed record Notice(string Severity, string Message, string? Code) : ScriptEntry;

    public sealed record NoticeLimitReached(long Retained) : ScriptEntry;

    // ErrorChar: where the server says the error is, in characters from the start of the text planned.
    // Loss: what went with the connection, null while it is still there.
    public sealed record Failed(CoreError Error, long? ErrorChar, SessionLoss? Loss = null) : ScriptEntry;

    public sealed record Cancelled : ScriptEntry;

    public sealed record TimedOut(bool ServerCancelled) : ScriptEntry;
}

// One Batch per batch the run reached, in order, and Finished last.
public abstract record ScriptEvent
{
    private ScriptEvent()
    {
    }

    // Transaction: where the batch left it, as far as a connection still there said.
    public sealed record Batch(
        int BatchIndex,
        IReadOnlyList<ScriptEntry> Entries,
        BatchVerdict Verdict,
        TransactionState Transaction,
        bool Lost,
        TimeSpan Elapsed) : ScriptEvent;

    // LossTold: the connection went, and the batch reports already said what went with it.
    public sealed record Finished(TransactionState Transaction, bool Lost, bool LossTold) : ScriptEvent;
}

public sealed record ScriptSummary(TransactionState Transaction, bool Lost, bool LossTold);

// Disposing it stops the run, and its events end where they were read to.
public sealed class ScriptRun : IDisposable
{
    private readonly Native.ScriptRun _run;
    private readonly RunWake _wake;
    // A tab can close while its run is read, so no native call starts once Dispose has.
    private readonly Lock _gate = new();
    private bool _disposed;
    private int _reading;

    internal ScriptRun(Native.ScriptRun run, RunWake wake, CancellationToken cancellationToken)
    {
        _run = run;
        _wake = wake;
        Completion = WaitForSummaryAsync(cancellationToken);
    }

    public Task<ScriptSummary> Completion { get; }

    // Events arrive on the enumerating context. Read once.
    public async IAsyncEnumerable<ScriptEvent> ReadEventsAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken = default)
    {
        if (Interlocked.Exchange(ref _reading, 1) == 1)
        {
            throw new InvalidOperationException("The run's events are already being read.");
        }

        // Resumes on the caller's context, which is where the events are meant to be read.
        while (await _wake.WaitAsync(cancellationToken))
        {
            if (Drain() is not { } natives)
            {
                yield break;
            }

            foreach (var native in natives)
            {
                var scriptEvent = Mapping.ScriptEvent(native);
                yield return scriptEvent;
                if (scriptEvent is ScriptEvent.Finished)
                {
                    yield break;
                }
            }
        }
    }

    // The set a ResultSet entry names; null once the run let go of it or is disposed.
    public ResultSet? GetResultSet(int setIndex)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(setIndex);
        lock (_gate)
        {
            if (_disposed)
            {
                return null;
            }

            return _run.ResultSet(checked((uint)setIndex)) is { } set ? new ResultSet(set, setIndex) : null;
        }
    }

    // The run lets go of the set's rows, which go once no ResultSet holds them; GetResultSet gives null for it after.
    public void ReleaseSet(int setIndex)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(setIndex);
        lock (_gate)
        {
            if (!_disposed)
            {
                _run.ReleaseSet(checked((uint)setIndex));
            }
        }
    }

    public void Cancel()
    {
        lock (_gate)
        {
            if (!_disposed)
            {
                _run.Cancel();
            }
        }
    }

    public void Dispose()
    {
        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            _disposed = true;
            _run.Cancel();
            _run.Dispose();
        }

        _wake.Close();
    }

    // Null once disposed. The drain also takes the wake, so the core calls again for the next events.
    private Native.ScriptRunEvent[]? Drain()
    {
        lock (_gate)
        {
            if (_disposed)
            {
                return null;
            }

            _wake.Take();
            return _run.DrainEvents();
        }
    }

    private async Task<ScriptSummary> WaitForSummaryAsync(CancellationToken cancellationToken)
    {
        using var registration = cancellationToken.UnsafeRegister(static state => ((ScriptRun)state!).Cancel(), this);
        return await CoreCall.RunAsync(() => SummaryAsync()).ConfigureAwait(false);
    }

    // A run disposed before its wait started was stopped by that dispose, on a connection nothing more is known of.
    private async Task<ScriptSummary> SummaryAsync() =>
        StartSummary() is { } summary
            ? Mapping.ScriptSummary(await summary.ConfigureAwait(false))
            : new ScriptSummary(TransactionState.Unknown, Lost: false, LossTold: false);

    private Task<Native.ScriptRunSummary>? StartSummary()
    {
        lock (_gate)
        {
            return _disposed ? null : _run.Outcome();
        }
    }
}
