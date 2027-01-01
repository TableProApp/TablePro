using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

// What Export database offers for one database, as the Linux app's dialog does: the whole of it, or where its schemas
// are its own, one schema of it.
public sealed class DumpPlan
{
    private const string RefusedInFileName = "<>:\"/\\|?*";

    private readonly DatabaseLayout _layout;
    private readonly string? _named;

    private DumpPlan(DatabaseLayout layout, string? database, string name, IReadOnlyList<string> schemas, int selected)
    {
        _layout = layout;
        _named = database;
        Database = database ?? name;
        Schemas = schemas;
        Selected = selected;
    }

    // The database the file holds, or the connection's name where it names none, which names the file.
    public string Database { get; }

    // The schemas offered after the whole database; empty where the database is the only choice.
    public IReadOnlyList<string> Schemas { get; }

    // 0 is the whole database, n the schema Schemas[n - 1].
    public int Selected { get; }

    // database is the one the window shows; where the server's databases are the catalog's schemas, the dump reads that
    // one by name, since the connection itself may be in another. schema is preselected where it is offered.
    public static DumpPlan For(
        DatabaseLayout layout, string? database, string name, IReadOnlyList<SchemaEntry> schemas, string? schema)
    {
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(schemas);
        if (layout != DatabaseLayout.WithSchemas)
        {
            return new DumpPlan(layout, database, name, [], 0);
        }

        var names = schemas.Where(entry => !entry.IsSystem).Select(entry => entry.Name).ToList();
        var selected = schema is null ? 0 : names.IndexOf(schema) + 1;
        return new DumpPlan(layout, database, name, names, selected);
    }

    public DumpScope Scope(int choice) => _layout switch
    {
        DatabaseLayout.AsSchemas when _named is { } database => new DumpScope.Schema(database),
        DatabaseLayout.AsSchemas => DumpScope.Database.Instance,
        _ when choice > 0 && choice <= Schemas.Count => new DumpScope.Schema(Schemas[choice - 1]),
        _ => DumpScope.Database.Instance,
    };

    // The database, the schema where one was picked, and the date, as the Linux app names the file. The extension is
    // in the name, so the save picker keeps .sql.gz whole.
    public string FileName(int choice, bool gzip, DateOnly date, string fallback)
    {
        ArgumentNullException.ThrowIfNull(fallback);
        var stem = Safe(Database, fallback);
        if (_layout == DatabaseLayout.WithSchemas && Scope(choice) is DumpScope.Schema schema)
        {
            stem += "-" + Safe(schema.Name, fallback);
        }

        stem += "-" + date.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
        return stem + (gzip ? ".sql.gz" : ".sql");
    }

    // Windows refuses these characters in a file name, and drops a dot or a space at either end of the stem.
    internal static string Safe(string name, string fallback)
    {
        var safe = new string([.. name.Select(c => char.IsControl(c) || RefusedInFileName.Contains(c) ? '_' : c)]);
        var trimmed = safe.Trim().Trim('.').Trim();
        return trimmed.Length == 0 ? fallback : trimmed;
    }
}

public static class SqlImportForm
{
    public static IReadOnlyList<string> Extensions { get; } = [".sql", ".gz"];

    // Run as one transaction only where the engine's DDL rolls back, and only with Stop: a failed statement leaves a
    // PostgreSQL transaction refusing the rest.
    public static SqlImportOptions Options(bool stopAtFirstError, bool oneTransaction, SqlTransfer transfer)
    {
        ArgumentNullException.ThrowIfNull(transfer);
        return new SqlImportOptions(
            stopAtFirstError ? SqlImportErrorPolicy.Stop : SqlImportErrorPolicy.Continue,
            stopAtFirstError && oneTransaction && transfer.OneTransaction);
    }

    // Null where the file's size is not known, so the bar runs without an end.
    public static double? Fraction(long bytesRead, long fileSize) =>
        fileSize > 0 ? Math.Clamp((double)bytesRead / fileSize, 0, 1) : null;
}

public enum SqlImportOutcome
{
    Finished,
    FinishedWithErrors,
    Stopped,
    Failed,
}

// What became of the import's work, beyond the statements counted.
public enum SqlImportKept
{
    // Everything ran, or nothing did.
    AsWritten,
    Committed,
    RolledBack,
    OpenRolledBack,

    // The commit or rollback failed; TransactionError says why.
    Unknown,

    // It ended early with no transaction of its own, so what ran before stays.
    RanBefore,
}

public enum ElapsedUnit
{
    UnderASecond,
    Seconds,
    Minutes,
}

// The import's finished page, as the Linux app's: a title, a line per fact, and the failures listed.
public sealed class SqlImportSummary
{
    public const int ListedFailures = 100;

    private SqlImportSummary(SqlImportReport report)
    {
        Report = report;
        Outcome = (report.End, report.Failed) switch
        {
            (SqlImportEnd.Completed, 0) => SqlImportOutcome.Finished,
            (SqlImportEnd.Completed, _) => SqlImportOutcome.FinishedWithErrors,
            (SqlImportEnd.Cancelled, _) => SqlImportOutcome.Stopped,
            _ => SqlImportOutcome.Failed,
        };
        StoppedAt = report.End is SqlImportEnd.Stopped && report.Failures.Count > 0 ? report.Failures[^1] : null;
        (Kept, TransactionError) = report.Transaction switch
        {
            TransactionOutcome.Committed => (SqlImportKept.Committed, null),
            TransactionOutcome.RolledBack => (SqlImportKept.RolledBack, null),
            TransactionOutcome.OpenRolledBack => (SqlImportKept.OpenRolledBack, null),
            TransactionOutcome.Unknown unknown => (SqlImportKept.Unknown, unknown.Error),
            _ when report.End is not SqlImportEnd.Completed && report.Statements > 0 => (SqlImportKept.RanBefore, null),
            _ => (SqlImportKept.AsWritten, (CoreError?)null),
        };
        Listed = [.. report.Failures.Take(ListedFailures)];
    }

    public SqlImportReport Report { get; }

    public SqlImportOutcome Outcome { get; }

    // The statement a stop at the first error stopped at.
    public SqlImportFailure? StoppedAt { get; }

    public SqlImportKept Kept { get; }

    public CoreError? TransactionError { get; }

    // The first failures, for the page; Copy details carries every one the report kept.
    public IReadOnlyList<SqlImportFailure> Listed { get; }

    // A statement that failed or was stopped can still have written, as a SQL Server batch or a MySQL DDL does, so
    // only a rollback of the whole file leaves the catalog as it was.
    public bool MayHaveChanged => Kept != SqlImportKept.RolledBack;

    public static SqlImportSummary For(SqlImportReport report)
    {
        ArgumentNullException.ThrowIfNull(report);
        return new SqlImportSummary(report);
    }

    public static (ElapsedUnit Unit, long Count) Elapsed(TimeSpan elapsed)
    {
        var seconds = (long)elapsed.TotalSeconds;
        return seconds switch
        {
            0 => (ElapsedUnit.UnderASecond, 0),
            < 60 => (ElapsedUnit.Seconds, seconds),
            _ => (ElapsedUnit.Minutes, seconds / 60),
        };
    }
}

// The files Back up database and Restore database ask for, and what their failures say, as the Linux app has them.
public static class FileBackupPlan
{
    public static IReadOnlyList<string> Extensions(DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(engine);
        return [.. engine.FileSuffixes.Select(suffix => "." + suffix)];
    }

    // Any file too, since a backup can have any name and the core checks what it holds.
    public static IReadOnlyList<string> OpenFilter(DatabaseEngine engine) => [.. Extensions(engine), "*"];

    // The database's own name and suffix with the date between them.
    public static string FileName(string? sourcePath, string connectionName, DatabaseEngine engine, DateOnly date, string fallback)
    {
        ArgumentNullException.ThrowIfNull(connectionName);
        ArgumentNullException.ThrowIfNull(fallback);
        var extensions = Extensions(engine);
        var own = Path.GetExtension(sourcePath);
        var extension = extensions.Contains(own, StringComparer.OrdinalIgnoreCase) ? own : extensions[0];
        var stem = DumpPlan.Safe(Path.GetFileNameWithoutExtension(sourcePath) ?? connectionName, fallback);
        return $"{stem}-{date.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture)}{extension}";
    }

    // Null leaves the error to the app's general words: one that names another file is about the database.
    public static string? BackupErrorKey(CoreError error, string destination)
    {
        ArgumentNullException.ThrowIfNull(error);
        return (error.Code, error.IoError) switch
        {
            (_, FileIoError.ResourceBusy) => "BackupErrorOpenInTablePro",
            _ when error.Path != destination => null,
            ("driver.file_not_found", _) => "BackupErrorMissingFolder",
            ("driver.file_access_denied", _) => "BackupErrorPermissionDenied",
            (_, FileIoError.StorageFull) => "BackupErrorDiskFull",
            ("driver.file_io", _) => "BackupErrorNotWritten",
            _ => null,
        };
    }

    // What the restore question says is discarded; none when nothing waits.
    public static IReadOnlyList<string> RestoreDiscardKeys(bool tableChanges, bool objectChanges) =>
    [
        .. tableChanges ? ["RestoreDiscardsTableChanges"] : Array.Empty<string>(),
        .. objectChanges ? ["RestoreDiscardsObjectChanges"] : Array.Empty<string>(),
    ];

    public static string? RestoreErrorKey(CoreError error, string source)
    {
        ArgumentNullException.ThrowIfNull(error);
        return (error.Code, error.IoError) switch
        {
            (_, FileIoError.ResourceBusy) => "BackupErrorOpenInTablePro",
            _ when error.Path != source => null,
            ("driver.not_a_database", _) => "RestoreErrorNotADatabase",
            ("driver.file_key_refused", _) => "RestoreErrorKeyRefused",
            _ => null,
        };
    }
}
