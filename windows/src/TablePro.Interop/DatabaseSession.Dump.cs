using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A whole database, or one schema of it.
public abstract record DumpScope
{
    private DumpScope()
    {
    }

    public sealed record Database : DumpScope
    {
        public static Database Instance { get; } = new();
    }

    public sealed record Schema(string Name) : DumpScope;
}

// What a dump wrote. Omitted lists the columns whose values have no SQL literal on the engine, written as NULL. Skipped
// lists the objects the file leaves out or carries without part of them. Unordered lists the tables whose foreign keys
// point at each other, written in the order they were listed.
public sealed record DumpReport(
    long Tables,
    long Rows,
    long Objects,
    IReadOnlyList<DumpOmitted> Omitted,
    IReadOnlyList<DumpSkip> Skipped,
    IReadOnlyList<TableName> Unordered);

public sealed record DumpOmitted(TableName Table, string Column, long Count);

public sealed record DumpSkip(DumpObjectKind Kind, string? Schema, string Name, DumpSkipReason Reason);

public enum DumpObjectKind
{
    Schema,
    Extension,
    Collation,
    Type,
    Sequence,
    Function,
    Procedure,
    Package,
    Table,
    Index,
    Constraint,
    ForeignKey,
    SequenceValue,
    Comment,
    View,
    MaterializedView,
    Trigger,
    Dictionary,

    // A kind this build does not name.
    Other,
}

public enum DumpSkipReason
{
    // The server gave no SQL for it.
    NoDefinition,
    Encrypted,

    // Its code is a .NET assembly.
    ClrRoutine,

    // A line in its definition, such as GO or /, would run as a command of its own.
    SplitsApart,
    HiddenSecret,

    // The dump writes no object of its kind, or a reason this build does not name.
    NotSupported,

    // In the file without the rows it stores, as a materialized view or a table of no columns.
    RowsNotCarried,

    // Its rows live on another server, which a load would write to.
    RemoteRows,

    // Row-level security shows the login only some of its rows, so none are in the file.
    RowsFiltered,
    NotReadable,

    // A partition loads with its parent's expression for a generated column whose own differs.
    ExpressionNotCarried,

    // A system-versioned table loads as an ordinary one with its period times.
    VersioningNotCarried,

    // A partitioned table loads as an ordinary one with all its rows.
    PartitioningNotCarried,
}

// What a dump has written so far, reported a few times a second while it runs.
public readonly record struct DumpProgress(long Rows, long TablesDone, long TablesTotal);

public sealed partial class DatabaseSession
{
    // A whole database or schema written to one SQL file. data writes the tables' rows as INSERTs; false writes only
    // their structure. gzip writes the file gzipped, as a .sql.gz. The file appears whole or not at all.
    public async Task<DumpReport> DumpDatabaseAsync(
        DumpScope scope,
        bool data,
        string path,
        bool gzip = false,
        IProgress<DumpProgress>? progress = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        Native.DumpScopeArg native = scope switch
        {
            DumpScope.Schema named => new Native.DumpScopeArg.Schema(named.Name),
            _ => new Native.DumpScopeArg.Database(),
        };
        using var counter = new Native.DumpProgress();
        var report = await Reporting(
                counter,
                progress,
                CoreCall.RunAsync(token => Handle.DumpDatabase(native, data, path, gzip, counter, token), cancellationToken))
            .ConfigureAwait(false);
        return new DumpReport(
            Mapping.Count(report.Tables),
            Mapping.Count(report.Rows),
            Mapping.Count(report.Objects),
            [.. report.Omitted.Select(omitted => new DumpOmitted(
                new TableName(omitted.Table.Schema, omitted.Table.Name), omitted.Column, Mapping.Count(omitted.Count)))],
            [.. report.Skipped.Select(skipped => new DumpSkip(
                Kind(skipped.Kind), skipped.Schema, skipped.Name, Reason(skipped.Reason)))],
            [.. report.Unordered.Select(table => new TableName(table.Schema, table.Name))]);
    }

    private static DumpObjectKind Kind(Native.DumpObjectKindTag kind) => kind switch
    {
        Native.DumpObjectKindTag.Schema => DumpObjectKind.Schema,
        Native.DumpObjectKindTag.Extension => DumpObjectKind.Extension,
        Native.DumpObjectKindTag.Collation => DumpObjectKind.Collation,
        Native.DumpObjectKindTag.Type => DumpObjectKind.Type,
        Native.DumpObjectKindTag.Sequence => DumpObjectKind.Sequence,
        Native.DumpObjectKindTag.Function => DumpObjectKind.Function,
        Native.DumpObjectKindTag.Procedure => DumpObjectKind.Procedure,
        Native.DumpObjectKindTag.Package => DumpObjectKind.Package,
        Native.DumpObjectKindTag.Table => DumpObjectKind.Table,
        Native.DumpObjectKindTag.Index => DumpObjectKind.Index,
        Native.DumpObjectKindTag.Constraint => DumpObjectKind.Constraint,
        Native.DumpObjectKindTag.ForeignKey => DumpObjectKind.ForeignKey,
        Native.DumpObjectKindTag.SequenceValue => DumpObjectKind.SequenceValue,
        Native.DumpObjectKindTag.Comment => DumpObjectKind.Comment,
        Native.DumpObjectKindTag.View => DumpObjectKind.View,
        Native.DumpObjectKindTag.MaterializedView => DumpObjectKind.MaterializedView,
        Native.DumpObjectKindTag.Trigger => DumpObjectKind.Trigger,
        Native.DumpObjectKindTag.Dictionary => DumpObjectKind.Dictionary,
        _ => DumpObjectKind.Other,
    };

    private static DumpSkipReason Reason(Native.DumpSkipReasonTag reason) => reason switch
    {
        Native.DumpSkipReasonTag.NoDefinition => DumpSkipReason.NoDefinition,
        Native.DumpSkipReasonTag.Encrypted => DumpSkipReason.Encrypted,
        Native.DumpSkipReasonTag.ClrRoutine => DumpSkipReason.ClrRoutine,
        Native.DumpSkipReasonTag.SplitsApart => DumpSkipReason.SplitsApart,
        Native.DumpSkipReasonTag.HiddenSecret => DumpSkipReason.HiddenSecret,
        Native.DumpSkipReasonTag.RowsNotCarried => DumpSkipReason.RowsNotCarried,
        Native.DumpSkipReasonTag.RemoteRows => DumpSkipReason.RemoteRows,
        Native.DumpSkipReasonTag.RowsFiltered => DumpSkipReason.RowsFiltered,
        Native.DumpSkipReasonTag.NotReadable => DumpSkipReason.NotReadable,
        Native.DumpSkipReasonTag.ExpressionNotCarried => DumpSkipReason.ExpressionNotCarried,
        Native.DumpSkipReasonTag.VersioningNotCarried => DumpSkipReason.VersioningNotCarried,
        Native.DumpSkipReasonTag.PartitioningNotCarried => DumpSkipReason.PartitioningNotCarried,
        _ => DumpSkipReason.NotSupported,
    };

    private static async Task<Native.DumpReportRecord> Reporting(
        Native.DumpProgress counter,
        IProgress<DumpProgress>? progress,
        Task<Native.DumpReportRecord> dump)
    {
        if (progress is null)
        {
            return await dump.ConfigureAwait(false);
        }

        using var timer = new PeriodicTimer(ProgressInterval);
        var reported = new DumpProgress(-1, -1, -1);
        while (!dump.IsCompleted)
        {
            var tick = timer.WaitForNextTickAsync().AsTask();
            await Task.WhenAny(dump, tick).ConfigureAwait(false);
            var latest = new DumpProgress(
                Mapping.Count(counter.Rows()),
                Mapping.Count(counter.TablesDone()),
                Mapping.Count(counter.TablesTotal()));
            if (latest != reported)
            {
                reported = latest;
                progress.Report(latest);
            }
        }

        return await dump.ConfigureAwait(false);
    }
}
