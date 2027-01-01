using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class DatabaseTransferTests
{
    private static readonly DateOnly Day = new(2026, 12, 11);

    private static readonly SchemaEntry[] Schemas =
    [
        new("public", IsDefault: true, IsSystem: false),
        new("pg_catalog", IsDefault: false, IsSystem: true),
        new("sales/eu", IsDefault: false, IsSystem: false),
    ];

    [Fact]
    public void ADatabaseWithSchemasOffersEachOfItsOwnAfterTheWhole()
    {
        var plan = DumpPlan.For(DatabaseLayout.WithSchemas, "shop", "Shop", Schemas, null);

        Assert.Equal(["public", "sales/eu"], plan.Schemas);
        Assert.Equal(0, plan.Selected);
        Assert.IsType<DumpScope.Database>(plan.Scope(0));
        Assert.Equal(new DumpScope.Schema("sales/eu"), plan.Scope(2));
    }

    [Fact]
    public void ASchemaRowPicksItsSchema()
    {
        var plan = DumpPlan.For(DatabaseLayout.WithSchemas, "shop", "Shop", Schemas, "sales/eu");

        Assert.Equal(2, plan.Selected);
    }

    [Fact]
    public void WhereDatabasesAreTheCatalogsSchemasTheDumpReadsTheOneTheWindowShowsByName()
    {
        var plan = DumpPlan.For(DatabaseLayout.AsSchemas, "analytics", "Shop", Schemas, null);

        Assert.Empty(plan.Schemas);
        Assert.Equal(new DumpScope.Schema("analytics"), plan.Scope(0));
        Assert.Equal("analytics-2026-12-11.sql", plan.FileName(0, gzip: false, Day, "database"));
    }

    [Fact]
    public void WithNoDatabaseNamedTheDumpReadsTheOneTheConnectionIsIn()
    {
        var plan = DumpPlan.For(DatabaseLayout.AsSchemas, null, "Shop", [], null);

        Assert.IsType<DumpScope.Database>(plan.Scope(0));
        Assert.Equal("Shop-2026-12-11.sql", plan.FileName(0, gzip: false, Day, "database"));
    }

    [Fact]
    public void AFileDatabaseIsDumpedWhole()
    {
        var plan = DumpPlan.For(DatabaseLayout.OneDatabase, null, "app", [], "main");

        Assert.Empty(plan.Schemas);
        Assert.IsType<DumpScope.Database>(plan.Scope(0));
    }

    [Fact]
    public void TheFileIsNamedAfterTheDatabaseTheSchemaAndTheDay()
    {
        var plan = DumpPlan.For(DatabaseLayout.WithSchemas, "shop", "Shop", Schemas, null);

        Assert.Equal("shop-sales_eu-2026-12-11.sql.gz", plan.FileName(2, gzip: true, Day, "database"));
        Assert.Equal("shop-2026-12-11.sql", plan.FileName(0, gzip: false, Day, "database"));
    }

    [Fact]
    public void ANameWithNothingAFileCanCarryTakesTheFallback()
    {
        var plan = DumpPlan.For(DatabaseLayout.OneDatabase, null, " .. ", [], null);
        var control = DumpPlan.For(DatabaseLayout.OneDatabase, "a\nb:c", "Shop", [], null);

        Assert.Equal("database-2026-12-11.sql", plan.FileName(0, gzip: false, Day, "database"));
        Assert.Equal("a_b_c-2026-12-11.sql", control.FileName(0, gzip: false, Day, "database"));
    }

    [Fact]
    public void OneTransactionGoesOnlyWithStopAndOnlyWhereTheEngineRollsDdlBack()
    {
        var rolls = new SqlTransfer(true, SaveGate.Run, true);
        var commits = new SqlTransfer(true, SaveGate.Run, false);

        Assert.Equal(
            new SqlImportOptions(SqlImportErrorPolicy.Stop, true),
            SqlImportForm.Options(stopAtFirstError: true, oneTransaction: true, rolls));
        Assert.Equal(
            new SqlImportOptions(SqlImportErrorPolicy.Continue, false),
            SqlImportForm.Options(stopAtFirstError: false, oneTransaction: true, rolls));
        Assert.Equal(
            new SqlImportOptions(SqlImportErrorPolicy.Stop, false),
            SqlImportForm.Options(stopAtFirstError: true, oneTransaction: true, commits));
    }

    [Fact]
    public void TheBarFollowsTheFileReadAndRunsWithoutAnEndWhereItsSizeIsUnknown()
    {
        Assert.Equal(0.5, SqlImportForm.Fraction(50, 100));
        Assert.Equal(1.0, SqlImportForm.Fraction(120, 100));
        Assert.Null(SqlImportForm.Fraction(50, 0));
    }

    [Fact]
    public void AStopNamesItsStatementAndWhatBecameOfTheTransaction()
    {
        var summary = SqlImportSummary.For(Report(SqlImportEnd.Stopped.Instance, TransactionOutcome.RolledBack.Instance));

        Assert.Equal(SqlImportOutcome.Failed, summary.Outcome);
        Assert.Equal(40, summary.StoppedAt?.Line);
        Assert.Equal(SqlImportKept.RolledBack, summary.Kept);
        Assert.False(summary.MayHaveChanged);
    }

    [Fact]
    public void AStopWithNoTransactionSaysWhatRanStays()
    {
        var summary = SqlImportSummary.For(Report(SqlImportEnd.Stopped.Instance, TransactionOutcome.AsWritten.Instance));

        Assert.Equal(SqlImportKept.RanBefore, summary.Kept);
        Assert.True(summary.MayHaveChanged);
    }

    [Fact]
    public void AFailedFirstBatchStillReadsTheCatalogAgainSinceItMayHaveWritten()
    {
        var report = Report(SqlImportEnd.Stopped.Instance, TransactionOutcome.AsWritten.Instance) with { Statements = 0 };

        Assert.True(SqlImportSummary.For(report).MayHaveChanged);
    }

    [Fact]
    public void ARunPastErrorsFinishesWithErrorsAndListsTheFirstHundred()
    {
        var failures = Enumerable.Range(1, 150)
            .Select(line => new SqlImportFailure(line, "INSERT", new SqlImportFault.CopyBinary()))
            .ToList();
        var report = Report(SqlImportEnd.Completed.Instance, TransactionOutcome.AsWritten.Instance) with
        {
            Failed = 150,
            Failures = failures,
        };

        var summary = SqlImportSummary.For(report);

        Assert.Equal(SqlImportOutcome.FinishedWithErrors, summary.Outcome);
        Assert.Equal(SqlImportSummary.ListedFailures, summary.Listed.Count);
        Assert.Equal(SqlImportKept.AsWritten, summary.Kept);
        Assert.Null(summary.StoppedAt);
    }

    [Fact]
    public void StopIsNotAFailureAndAnUnknownCommitCarriesItsError()
    {
        var error = new CoreError("driver.connection_lost", ["driver.connection_lost"], "lost", null, null);
        var summary = SqlImportSummary.For(Report(SqlImportEnd.Cancelled.Instance, new TransactionOutcome.Unknown(error)));

        Assert.Equal(SqlImportOutcome.Stopped, summary.Outcome);
        Assert.Equal(SqlImportKept.Unknown, summary.Kept);
        Assert.Same(error, summary.TransactionError);
    }

    [Fact]
    public void ACleanRunFinishes()
    {
        var report = Report(SqlImportEnd.Completed.Instance, TransactionOutcome.Committed.Instance) with
        {
            Failed = 0,
            Failures = [],
        };

        Assert.Equal(SqlImportOutcome.Finished, SqlImportSummary.For(report).Outcome);
    }

    [Theory]
    [InlineData(0.4, ElapsedUnit.UnderASecond, 0)]
    [InlineData(3, ElapsedUnit.Seconds, 3)]
    [InlineData(59.9, ElapsedUnit.Seconds, 59)]
    [InlineData(125, ElapsedUnit.Minutes, 2)]
    public void TheTimeTakenIsSaidInTheLargestWholeUnit(double seconds, ElapsedUnit unit, long count)
    {
        Assert.Equal((unit, count), SqlImportSummary.Elapsed(TimeSpan.FromSeconds(seconds)));
    }

    private static readonly DatabaseEngine s_sqlite =
        new("sqlite", "SQLite", DataModel.Relational, null, ["sqlite3", "sqlite", "db", "db3"]) { BacksUpToFile = true };

    [Theory]
    [InlineData("shop.db", "shop-2026-12-11.db")]
    [InlineData("shop.SQLite", "shop-2026-12-11.SQLite")]
    [InlineData("shop.data", "shop-2026-12-11.sqlite3")]
    [InlineData("shop", "shop-2026-12-11.sqlite3")]
    public void ABackupIsNamedAfterTheDatabaseFileAndTheDay(string file, string expected) =>
        Assert.Equal(expected, FileBackupPlan.FileName(Path.Combine(Path.GetTempPath(), file), "Shop", s_sqlite, Day, "database"));

    [Theory]
    [InlineData("shop:eu", "shop_eu-2026-12-11.sqlite3")]
    [InlineData(" .. ", "database-2026-12-11.sqlite3")]
    public void ABackupWithNoFileToNameItTakesTheConnectionsName(string connection, string expected) =>
        Assert.Equal(expected, FileBackupPlan.FileName(null, connection, s_sqlite, Day, "database"));

    [Fact]
    public void ARestoreTakesABackupWithAnySuffix() =>
        Assert.Equal([".sqlite3", ".sqlite", ".db", ".db3", "*"], FileBackupPlan.OpenFilter(s_sqlite));

    [Theory]
    [InlineData("driver.file_io", FileIoError.ResourceBusy, "BackupErrorOpenInTablePro")]
    [InlineData("driver.file_io", FileIoError.StorageFull, "BackupErrorDiskFull")]
    [InlineData("driver.file_io", FileIoError.Other, "BackupErrorNotWritten")]
    [InlineData("driver.file_not_found", null, "BackupErrorMissingFolder")]
    [InlineData("driver.file_access_denied", null, "BackupErrorPermissionDenied")]
    [InlineData("driver.busy", null, null)]
    public void ABackupThatFailedSaysWhatIsWrongWithItsFile(string code, FileIoError? io, string? key) =>
        Assert.Equal(key, FileBackupPlan.BackupErrorKey(Failure(code, "backup.db", io), "backup.db"));

    [Theory]
    [InlineData("driver.file_io", FileIoError.ResourceBusy, "BackupErrorOpenInTablePro")]
    [InlineData("driver.file_io", FileIoError.Other, null)]
    [InlineData("driver.not_a_database", null, "RestoreErrorNotADatabase")]
    [InlineData("driver.file_key_refused", null, "RestoreErrorKeyRefused")]
    public void ARestoreThatFailedSaysWhatIsWrongWithTheBackup(string code, FileIoError? io, string? key) =>
        Assert.Equal(key, FileBackupPlan.RestoreErrorKey(Failure(code, "backup.db", io), "backup.db"));

    [Fact]
    public void TheRestoreQuestionSaysWhatIsDiscardedOnlyWhenSomethingWaits()
    {
        Assert.Empty(FileBackupPlan.RestoreDiscardKeys(tableChanges: false, objectChanges: false));
        Assert.Equal(
            ["RestoreDiscardsTableChanges", "RestoreDiscardsObjectChanges"],
            FileBackupPlan.RestoreDiscardKeys(tableChanges: true, objectChanges: true));
        Assert.Equal(
            ["RestoreDiscardsObjectChanges"],
            FileBackupPlan.RestoreDiscardKeys(tableChanges: false, objectChanges: true));
    }

    [Fact]
    public void AFailureThatNamesTheDatabaseIsNotSaidOfTheBackup()
    {
        Assert.Null(FileBackupPlan.BackupErrorKey(Failure("driver.file_not_found", "shop.db"), "backup.db"));
        Assert.Null(FileBackupPlan.RestoreErrorKey(Failure("driver.not_a_database", "shop.db"), "backup.db"));
    }

    private static CoreError Failure(string code, string path, FileIoError? io = null) =>
        new(code, [code], "message", null, path) { IoError = io };

    private static SqlImportReport Report(SqlImportEnd end, TransactionOutcome transaction) => new(
        end,
        Statements: 12,
        Skipped: 2,
        Failed: 1,
        [new SqlImportFailure(40, "INSERT INTO t VALUES (1)", new SqlImportFault.FileEndsTransaction())],
        transaction,
        TimeSpan.FromSeconds(3));
}
