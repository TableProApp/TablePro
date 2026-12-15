using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// The maintenance operations an engine offers, as a menu words them (core 0135).
public enum MaintenanceOperation
{
    Vacuum,
    Analyze,
    Reindex,
    Cluster,
    Optimize,
    Check,
    Repair,
    IntegrityCheck,
}

// Where an operation can act: a single object, either, or a whole database alone.
public enum MaintenanceScope
{
    ObjectOnly,
    ObjectOrDatabase,
    Database,
}

// One value an operation takes for the run; no choices is a toggle that holds true or false.
public sealed record MaintenanceOptionInfo(string Key, IReadOnlyList<string> Choices, string Default);

// What the engine offers for one operation, as the menu filters it by the object's kind.
public sealed record MaintenanceOpInfo(
    MaintenanceOperation Operation,
    MaintenanceScope Scope,
    IReadOnlyList<ObjectKind> AppliesTo,
    IReadOnlyList<MaintenanceOptionInfo> Options);

// The object a run names; a table with no schema is the engine's default schema, and a schema alone names a whole
// schema where the engine has a form for one.
public sealed record MaintenanceTargetArg(string? Database, string? Schema, string? Table);

// MySQL reports a failed repair as rows and PostgreSQL a skipped vacuum as a warning, both under a success.
public enum MaintenanceNoteLevel
{
    Info,
    Warning,
    Problem,
}

public sealed record MaintenanceNote(MaintenanceNoteLevel Level, string Text);

public abstract record MaintenanceOutcome
{
    private MaintenanceOutcome()
    {
    }

    public sealed record Done(IReadOnlyList<MaintenanceNote> Notes) : MaintenanceOutcome;

    // Nothing ran to the end; the server refused a statement.
    public sealed record Failed(CoreError Error) : MaintenanceOutcome;

    // A statement never answered, so what ran before it is unproven.
    public sealed record Unknown(CoreError Error) : MaintenanceOutcome;
}

// One planned maintenance run, which runs only the statements it was planned with, once.
public sealed class MaintenancePlan : IDisposable
{
    private readonly Native.MaintenancePlan _plan;

    internal MaintenancePlan(Native.MaintenancePlan plan)
    {
        _plan = plan;
        Statements = plan.Statements();
        Gate = Mapping.Gate(plan.Gate());
    }

    public IReadOnlyList<string> Statements { get; }

    // A run asks at every level but Read-only, which refuses; Safe Mode's silent level runs without a question, as an
    // editor run does.
    public SaveGate Gate { get; }

    // Confirmed says the gate's question was answered; nothing is sent when the level or the plan moved since.
    public async Task<MaintenanceOutcome> RunAsync(bool confirmed, CancellationToken cancellationToken = default)
    {
        var outcome = await CoreCall.RunAsync(token => _plan.Run(confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.MaintenanceOutcome.Done done => new MaintenanceOutcome.Done([.. done.Notes.Select(Note)]),
            Native.MaintenanceOutcome.Failed failed => new MaintenanceOutcome.Failed(Mapping.Error(failed.Error)),
            Native.MaintenanceOutcome.Unknown unknown => new MaintenanceOutcome.Unknown(Mapping.Error(unknown.Error)),
            _ => throw new InvalidOperationException("The core reported a maintenance outcome this build does not know."),
        };
    }

    public void Dispose() => _plan.Dispose();

    private static MaintenanceNote Note(Native.MaintenanceNote note) => new(
        note.Level switch
        {
            Native.MaintenanceNoteLevel.Warning => MaintenanceNoteLevel.Warning,
            Native.MaintenanceNoteLevel.Problem => MaintenanceNoteLevel.Problem,
            _ => MaintenanceNoteLevel.Info,
        },
        note.Text);
}

public sealed partial class DatabaseSession
{
    // Read again on each call; empty where the engine offers nothing.
    public IReadOnlyList<MaintenanceOpInfo> MaintenanceOperations()
    {
        var offered = CoreCall.Run(_session.MaintenanceOperations);
        return [.. offered.Select(Info)];
    }

    // At the connection's Safe Mode level now; an option the operation does not take, or a target it has no form for,
    // throws a catalog.* code.
    public MaintenancePlan PlanMaintenance(
        MaintenanceOperation operation,
        IReadOnlyDictionary<string, string> options,
        MaintenanceTargetArg target)
    {
        ArgumentNullException.ThrowIfNull(options);
        ArgumentNullException.ThrowIfNull(target);
        var asked = new Dictionary<string, string>();
        foreach (var (key, value) in options)
        {
            asked[key] = value;
        }

        var planned = CoreCall.Run(() => _session.PlanMaintenance(
            Operation(operation),
            asked,
            new Native.MaintenanceTargetArg(target.Database, target.Schema, target.Table)));
        return new MaintenancePlan(planned);
    }

    private static MaintenanceOpInfo Info(Native.MaintenanceOpInfo info) => new(
        Operation(info.Operation),
        Scope(info.Scope),
        [.. info.AppliesTo.Select(kind => Mapping.Kind(kind))],
        [.. info.Options.Select(option => new MaintenanceOptionInfo(option.Key, option.Choices, option.Default))]);

    private static MaintenanceOperation Operation(Native.MaintenanceOperationTag operation) => operation switch
    {
        Native.MaintenanceOperationTag.Vacuum => MaintenanceOperation.Vacuum,
        Native.MaintenanceOperationTag.Analyze => MaintenanceOperation.Analyze,
        Native.MaintenanceOperationTag.Reindex => MaintenanceOperation.Reindex,
        Native.MaintenanceOperationTag.Cluster => MaintenanceOperation.Cluster,
        Native.MaintenanceOperationTag.Optimize => MaintenanceOperation.Optimize,
        Native.MaintenanceOperationTag.Check => MaintenanceOperation.Check,
        Native.MaintenanceOperationTag.Repair => MaintenanceOperation.Repair,
        Native.MaintenanceOperationTag.IntegrityCheck => MaintenanceOperation.IntegrityCheck,
        _ => throw new ArgumentOutOfRangeException(nameof(operation), operation, "An operation the core does not offer."),
    };

    private static Native.MaintenanceOperationTag Operation(MaintenanceOperation operation) => operation switch
    {
        MaintenanceOperation.Vacuum => Native.MaintenanceOperationTag.Vacuum,
        MaintenanceOperation.Analyze => Native.MaintenanceOperationTag.Analyze,
        MaintenanceOperation.Reindex => Native.MaintenanceOperationTag.Reindex,
        MaintenanceOperation.Cluster => Native.MaintenanceOperationTag.Cluster,
        MaintenanceOperation.Optimize => Native.MaintenanceOperationTag.Optimize,
        MaintenanceOperation.Check => Native.MaintenanceOperationTag.Check,
        MaintenanceOperation.Repair => Native.MaintenanceOperationTag.Repair,
        MaintenanceOperation.IntegrityCheck => Native.MaintenanceOperationTag.IntegrityCheck,
        _ => throw new ArgumentOutOfRangeException(nameof(operation), operation, "A maintenance operation the core does not know."),
    };

    private static MaintenanceScope Scope(Native.MaintenanceScopeTag scope) => scope switch
    {
        Native.MaintenanceScopeTag.Object => MaintenanceScope.ObjectOnly,
        Native.MaintenanceScopeTag.ObjectOrDatabase => MaintenanceScope.ObjectOrDatabase,
        _ => MaintenanceScope.Database,
    };
}
