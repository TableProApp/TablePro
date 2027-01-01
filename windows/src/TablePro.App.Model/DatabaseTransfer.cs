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
    private static string Safe(string name, string fallback)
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

// File-based backup and restore naming, picker extensions, and path-aware error keys, matching the Linux app.
public static class FileBackupPlan
{
    private const string RefusedInFileName = "<>:\"/\\|?*";

    public static IReadOnlyList<string> Extensions(DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(engine);
        return [.. engine.FileSuffixes.Select(NormalizeExtension)];
    }

    public static string? DefaultExtension(DatabaseEngine engine)
    {
        ArgumentNullException.ThrowIfNull(engine);
        return engine.FileSuffixes.Count > 0 ? NormalizeExtension(engine.FileSuffixes[0]) : null;
    }

    public static string FileName(string? sourcePath, string connectionName, DatabaseEngine engine, DateOnly date, string fallback)
    {
        ArgumentNullException.ThrowIfNull(connectionName);
        ArgumentNullException.ThrowIfNull(engine);
        ArgumentNullException.ThrowIfNull(fallback);
        var hasSource = !string.IsNullOrWhiteSpace(sourcePath);
        var stemSource = hasSource ? Path.GetFileNameWithoutExtension(sourcePath!) : connectionName;
        var stem = Safe(stemSource, fallback);
        var name = $"{stem}-{date.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture)}";
        var sourceExt = hasSource ? Path.GetExtension(sourcePath!) : string.Empty;
        var known = !string.IsNullOrEmpty(sourceExt)
            && engine.FileSuffixes.Any(suffix => string.Equals(NormalizeExtension(suffix), sourceExt, StringComparison.OrdinalIgnoreCase));
        var ext = known ? sourceExt : DefaultExtension(engine);
        return ext is null ? name : name + ext;
    }

    public static string? BackupErrorKey(CoreError error, string destination)
    {
        ArgumentNullException.ThrowIfNull(error);
        ArgumentNullException.ThrowIfNull(destination);
        if (error.IoError == FileIoError.ResourceBusy)
        {
            return "BackupErrorOpenInTablePro";
        }

        return PathsEqual(error.Path, destination)
            ? error.Code switch
            {
                "driver.file_not_found" => "BackupErrorMissingFolder",
                "driver.file_access_denied" => "BackupErrorPermissionDenied",
                _ => null,
            }
            : null;
    }

    public static string? RestoreErrorKey(CoreError error, string source)
    {
        ArgumentNullException.ThrowIfNull(error);
        ArgumentNullException.ThrowIfNull(source);
        if (error.IoError == FileIoError.ResourceBusy)
        {
            return "BackupErrorOpenInTablePro";
        }

        return PathsEqual(error.Path, source)
            ? error.Code switch
            {
                "driver.not_a_database" => "RestoreErrorNotADatabase",
                "driver.file_key_refused" => "RestoreErrorKeyRefused",
                _ => null,
            }
            : null;
    }

    private static string NormalizeExtension(string suffix) => suffix.StartsWith('.') ? suffix : "." + suffix;

    private static bool PathsEqual(string? left, string right) =>
        TryGetFullPath(left) is { } a
        && TryGetFullPath(right) is { } b
        && string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    private static string? TryGetFullPath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return null;
        }

        try
        {
            return Path.GetFullPath(path);
        }
        catch (Exception exception) when (exception is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return null;
        }
    }

    private static string Safe(string name, string fallback)
    {
        var safe = new string([.. name.Select(c => char.IsControl(c) || RefusedInFileName.Contains(c) ? '_' : c)]);
        var trimmed = safe.Trim().Trim('.').Trim();
        return trimmed.Length == 0 ? fallback : trimmed;
    }
}
