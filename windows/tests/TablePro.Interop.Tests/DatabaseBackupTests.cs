namespace TablePro.Interop.Tests;

public sealed class DatabaseBackupTests
{
    [Fact]
    public async Task EngineReportsWhetherItBacksUpToAFile()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var sqlite = database.Core.Engines.Single(engine => engine.Id == "sqlite");
        var duckdb = database.Core.Engines.Single(engine => engine.Id == "duckdb");

        Assert.True(sqlite.BacksUpToFile);
        Assert.False(duckdb.BacksUpToFile);
    }

    [Fact]
    public async Task BackupAndRestoreRoundTripAWriteAheadLogDatabase()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("PRAGMA journal_mode = WAL");
        await database.ExecuteAsync("INSERT INTO people VALUES (99, 'Edsger', 'Dutch')");
        var backup = Beside(database, "backup.db");

        await database.Session.BackUpFileAsync(backup, cancellationToken);
        await database.ExecuteAsync("DELETE FROM people");
        Assert.Equal(0, await CountAsync(database, "people", cancellationToken));

        await database.Session.RestoreFromFileAsync(backup, cancellationToken);

        Assert.Equal(SqliteDatabase.PeopleRows + 1, await CountAsync(database, "people", cancellationToken));
    }

    [Fact]
    public async Task RestoreRefusesARelativePathAndTheOpenDatabaseFile()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();

        var relative = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.RestoreFromFileAsync("backup.db", cancellationToken));
        Assert.Equal("ffi.restore_bad_path", relative.Code);

        var sameFile = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.RestoreFromFileAsync(database.Path, cancellationToken));
        Assert.Equal("driver.file_io", sameFile.Code);
        Assert.Equal(FileIoError.ResourceBusy, sameFile.Error.IoError);
    }

    [Fact]
    public async Task RestoreRefusesANonDatabaseFile()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var bogus = Beside(database, "not-a-db.sqlite");
        await File.WriteAllTextAsync(bogus, "not a sqlite file", cancellationToken);

        var error = await Assert.ThrowsAsync<TableProException>(
            () => database.Session.RestoreFromFileAsync(bogus, cancellationToken));

        Assert.Equal("driver.not_a_database", error.Code);
        Assert.Equal(bogus, error.Error.Path);
    }

    private static string Beside(SqliteDatabase database, string name) =>
        Path.Combine(Path.GetDirectoryName(database.Path)!, name);

    private static async Task<long> CountAsync(SqliteDatabase database, string table, CancellationToken cancellationToken)
    {
        using var run = database.Editor.Run($"SELECT count(*) FROM {table}", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("The read held no set.");
        return long.Parse(set.GetCellText(0, 0)!, System.Globalization.CultureInfo.InvariantCulture);
    }
}
