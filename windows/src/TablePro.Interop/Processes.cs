using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Cancelling stops the session's statement and leaves it open; terminating ends the session.
public enum ProcessAction
{
    Cancel,
    Terminate,
}

// What a list says about a session; an engine keeps only some of them.
public enum ProcessColumn
{
    Id,
    User,
    Database,
    Client,
    Application,
    Command,
    State,
    OpenTransactions,
    Seconds,
    Query,
}

public enum ProcessActivity
{
    Running,

    // Held up by a lock or another resource.
    Waiting,
    Idle,

    // No statement runs, and the transaction left open still holds its locks.
    IdleInTransaction,

    // The engine's word is for something else, or the server hides it from this login.
    Other,
}

// Only the id is certain, and a server reuses it: SessionKey tells the session from a later one, StatementKey its statement, LinkGeneration its server.
public sealed record ServerProcessInfo(
    long Id,
    ulong LinkGeneration,
    string? SessionKey,
    string? StatementKey,
    string? User,
    string? Database,
    string? Client,
    string? Application,
    string? Command,
    string? State,
    long? OpenTransactions,
    long? Seconds,
    string? Query,
    ProcessActivity Activity,
    IReadOnlyList<ProcessAction> Actions)
{
    public bool IsSameSession(ServerProcessInfo other)
    {
        ArgumentNullException.ThrowIfNull(other);
        return Id == other.Id && string.Equals(SessionKey, other.SessionKey, StringComparison.Ordinal);
    }
}

// Columns holds what the engine keeps, in the order to show it.
public sealed record ServerProcessList(IReadOnlyList<ProcessColumn> Columns, IReadOnlyList<ServerProcessInfo> Processes);

public abstract record ProcessOutcome
{
    private ProcessOutcome()
    {
    }

    public sealed record Done : ProcessOutcome;

    // The session ended or moved to another statement since it was listed, so the action did nothing.
    public sealed record Changed : ProcessOutcome;

    public sealed record Failed(CoreError Error) : ProcessOutcome;

    // The statement never answered, so only a new list tells what became of the session.
    public sealed record Unknown(CoreError Error) : ProcessOutcome;
}

public sealed class ProcessActionPlan : IDisposable
{
    private readonly Native.ProcessActionPlan _plan;

    internal ProcessActionPlan(Native.ProcessActionPlan plan)
    {
        _plan = plan;
        Statement = plan.Statement();
        Gate = Mapping.Gate(plan.Gate());
    }

    public string Statement { get; }

    // Terminate asks at every level but Read-only, which refuses.
    public SaveGate Gate { get; }

    // Confirmed says the gate's question was answered. Runs once; a throw says the statement was not sent.
    public async Task<ProcessOutcome> RunAsync(bool confirmed, CancellationToken cancellationToken = default)
    {
        var outcome = await CoreCall.RunAsync(token => _plan.Run(confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.ProcessOutcome.Done => new ProcessOutcome.Done(),
            Native.ProcessOutcome.Changed => new ProcessOutcome.Changed(),
            Native.ProcessOutcome.Failed failed => new ProcessOutcome.Failed(Mapping.Error(failed.Error)),
            Native.ProcessOutcome.Unknown unknown => new ProcessOutcome.Unknown(Mapping.Error(unknown.Error)),
            _ => throw new InvalidOperationException("The core reported a process outcome this build does not know."),
        };
    }

    public void Dispose() => _plan.Dispose();
}

public sealed partial class DatabaseSession
{
    // Empty where the engine keeps no list the app shows.
    public IReadOnlyList<ProcessAction> ServerProcessActions() =>
        [.. CoreCall.Run(_session.ServerProcessActions).Select(ActionOf)];

    public async Task<ServerProcessList> ServerProcessesAsync(CancellationToken cancellationToken = default)
    {
        var listed = await CoreCall.RunAsync(token => _session.ServerProcesses(token), cancellationToken)
            .ConfigureAwait(false);
        return new ServerProcessList([.. listed.Columns.Select(ColumnOf)], [.. listed.Processes.Select(ProcessOf)]);
    }

    // At the connection's Safe Mode level now, on a process as it was listed.
    public ProcessActionPlan PlanProcessAction(ProcessAction action, ServerProcessInfo process)
    {
        ArgumentNullException.ThrowIfNull(process);
        var planned = CoreCall.Run(() => _session.PlanProcessAction(NativeAction(action), NativeProcess(process)));
        return new ProcessActionPlan(planned);
    }

    private static ServerProcessInfo ProcessOf(Native.ServerProcessInfo process) => new(
        process.Id,
        process.LinkGeneration,
        process.SessionKey,
        process.StatementKey,
        process.User,
        process.Database,
        process.Client,
        process.Application,
        process.Command,
        process.State,
        process.OpenTransactions,
        process.Seconds,
        process.Query,
        ActivityOf(process.Activity),
        [.. process.Actions.Select(ActionOf)]);

    private static Native.ServerProcessInfo NativeProcess(ServerProcessInfo process) => new(
        process.Id,
        process.LinkGeneration,
        process.SessionKey,
        process.StatementKey,
        process.User,
        process.Database,
        process.Client,
        process.Application,
        process.Command,
        process.State,
        process.OpenTransactions,
        process.Seconds,
        process.Query,
        NativeActivity(process.Activity),
        [.. process.Actions.Select(NativeAction)]);

    private static ProcessAction ActionOf(Native.ProcessActionTag action) => action switch
    {
        Native.ProcessActionTag.Cancel => ProcessAction.Cancel,
        Native.ProcessActionTag.Terminate => ProcessAction.Terminate,
        _ => throw new ArgumentOutOfRangeException(nameof(action), action, "This build does not know the action."),
    };

    private static Native.ProcessActionTag NativeAction(ProcessAction action) => action switch
    {
        ProcessAction.Cancel => Native.ProcessActionTag.Cancel,
        ProcessAction.Terminate => Native.ProcessActionTag.Terminate,
        _ => throw new ArgumentOutOfRangeException(nameof(action), action, "The core does not know the action."),
    };

    private static ProcessColumn ColumnOf(Native.ProcessColumnTag column) => column switch
    {
        Native.ProcessColumnTag.Id => ProcessColumn.Id,
        Native.ProcessColumnTag.User => ProcessColumn.User,
        Native.ProcessColumnTag.Database => ProcessColumn.Database,
        Native.ProcessColumnTag.Client => ProcessColumn.Client,
        Native.ProcessColumnTag.Application => ProcessColumn.Application,
        Native.ProcessColumnTag.Command => ProcessColumn.Command,
        Native.ProcessColumnTag.State => ProcessColumn.State,
        Native.ProcessColumnTag.OpenTransactions => ProcessColumn.OpenTransactions,
        Native.ProcessColumnTag.Seconds => ProcessColumn.Seconds,
        Native.ProcessColumnTag.Query => ProcessColumn.Query,
        _ => throw new ArgumentOutOfRangeException(nameof(column), column, "This build does not know the column."),
    };

    private static ProcessActivity ActivityOf(Native.ProcessActivityTag activity) => activity switch
    {
        Native.ProcessActivityTag.Running => ProcessActivity.Running,
        Native.ProcessActivityTag.Waiting => ProcessActivity.Waiting,
        Native.ProcessActivityTag.Idle => ProcessActivity.Idle,
        Native.ProcessActivityTag.IdleInTransaction => ProcessActivity.IdleInTransaction,
        Native.ProcessActivityTag.Other => ProcessActivity.Other,
        _ => throw new ArgumentOutOfRangeException(nameof(activity), activity, "This build does not know the activity."),
    };

    private static Native.ProcessActivityTag NativeActivity(ProcessActivity activity) => activity switch
    {
        ProcessActivity.Running => Native.ProcessActivityTag.Running,
        ProcessActivity.Waiting => Native.ProcessActivityTag.Waiting,
        ProcessActivity.Idle => Native.ProcessActivityTag.Idle,
        ProcessActivity.IdleInTransaction => Native.ProcessActivityTag.IdleInTransaction,
        ProcessActivity.Other => Native.ProcessActivityTag.Other,
        _ => throw new ArgumentOutOfRangeException(nameof(activity), activity, "The core does not know the activity."),
    };
}
