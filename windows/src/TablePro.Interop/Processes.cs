using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// What the app may ask the server to do to a session: cancelling stops its statement and leaves it open, terminating
// ends the session itself.
public enum ProcessAction
{
    Cancel,
    Terminate,
}

// One session the server holds, as the core read it from the engine's process list. Only the id is guaranteed: a
// server that hides another account's session hides most of the rest of its row.
public sealed record ServerProcessInfo(
    long Id,
    string? User,
    string? Database,
    string? Client,
    string? State,
    string? Command,
    long? Seconds,
    string? Query);

public abstract record ProcessOutcome
{
    private ProcessOutcome()
    {
    }

    public sealed record Done : ProcessOutcome;

    // The server refused the statement.
    public sealed record Failed(CoreError Error) : ProcessOutcome;

    // The statement never answered, so only the server can say whether the session is still there.
    public sealed record Unknown(CoreError Error) : ProcessOutcome;
}

// One planned action on one session, which runs only the statement it was planned with, once.
public sealed class ProcessActionPlan : IDisposable
{
    private readonly Native.ProcessActionPlan _plan;

    internal ProcessActionPlan(Native.ProcessActionPlan plan)
    {
        _plan = plan;
        Action = ProcessActionOf(plan.Action());
        Id = plan.Id();
        Statement = plan.Statement();
        Gate = Mapping.Gate(plan.Gate());
    }

    public ProcessAction Action { get; }

    public long Id { get; }

    public string Statement { get; }

    // A write asks at every level but Read-only, which refuses; Safe Mode's silent level runs without a question.
    public SaveGate Gate { get; }

    // Confirmed says the gate's question was answered; nothing is sent when the level or the plan moved since.
    public async Task<ProcessOutcome> RunAsync(bool confirmed, CancellationToken cancellationToken = default)
    {
        var outcome = await CoreCall.RunAsync(token => _plan.Run(confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.ProcessOutcome.Done _ => new ProcessOutcome.Done(),
            Native.ProcessOutcome.Failed failed => new ProcessOutcome.Failed(Mapping.Error(failed.Error)),
            Native.ProcessOutcome.Unknown unknown => new ProcessOutcome.Unknown(Mapping.Error(unknown.Error)),
            _ => throw new InvalidOperationException("The core reported a process outcome this build does not know."),
        };
    }

    public void Dispose() => _plan.Dispose();

    private static ProcessAction ProcessActionOf(Native.ProcessActionTag action) => action switch
    {
        Native.ProcessActionTag.Cancel => ProcessAction.Cancel,
        Native.ProcessActionTag.Terminate => ProcessAction.Terminate,
        _ => throw new ArgumentOutOfRangeException(nameof(action), action, "A process action the core does not know."),
    };
}

public sealed partial class DatabaseSession
{
    // Read again on each call; empty where the engine keeps no process list the app shows.
    public IReadOnlyList<ProcessAction> ServerProcessActions()
    {
        var offered = CoreCall.Run(_session.ServerProcessActions);
        return [.. offered.Select(ProcessActionOf)];
    }

    // The server's sessions read on an editor session of its own, so a workspace transaction never sees the statement.
    public async Task<IReadOnlyList<ServerProcessInfo>> ServerProcessesAsync(
        CancellationToken cancellationToken = default)
    {
        var listed = await CoreCall.RunAsync(token => _session.ServerProcesses(token), cancellationToken)
            .ConfigureAwait(false);
        return [.. listed.Select(Info)];
    }

    // At the connection's Safe Mode level now; an action the engine does not take throws an admin.* code.
    public ProcessActionPlan PlanProcessAction(ProcessAction action, long id)
    {
        var planned = CoreCall.Run(() => _session.PlanProcessAction(NativeAction(action), id));
        return new ProcessActionPlan(planned);
    }

    private static ServerProcessInfo Info(Native.ServerProcessInfo process) => new(
        process.Id,
        process.User,
        process.Database,
        process.Client,
        process.State,
        process.Command,
        process.Seconds,
        process.Query);

    private static ProcessAction ProcessActionOf(Native.ProcessActionTag action) => action switch
    {
        Native.ProcessActionTag.Cancel => ProcessAction.Cancel,
        Native.ProcessActionTag.Terminate => ProcessAction.Terminate,
        _ => throw new ArgumentOutOfRangeException(nameof(action), action, "A process action the core does not know."),
    };

    private static Native.ProcessActionTag NativeAction(ProcessAction action) => action switch
    {
        ProcessAction.Cancel => Native.ProcessActionTag.Cancel,
        ProcessAction.Terminate => Native.ProcessActionTag.Terminate,
        _ => throw new ArgumentOutOfRangeException(
            nameof(action),
            action,
            "A process action this build does not know."),
    };
}
