namespace TablePro.Interop.Tests;

public sealed class FileAccessTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-file-access-").FullName;
    private readonly TableProCore _core;

    public FileAccessTests() =>
        _core = TableProCore.Create(
            new HostConfiguration("test", Path.Combine(_directory, "library")), new MemorySecretStore());

    public void Dispose()
    {
        _core.Dispose();
        try
        {
            Directory.Delete(_directory, recursive: true);
        }
        catch (IOException)
        {
            // The database closes on the core's own threads, which can still hold it here on Windows.
        }
    }

    // The core would read the surrogate as U+FFFD and open or write the file of that name instead.
    [Fact]
    public async Task APathWithALoneSurrogateIsRefusedBeforeTheCoreSeesIt()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var lone = Path.Combine(_directory, "shop" + '\uD83D' + ".duckdb");
        var replaced = Path.Combine(_directory, "shop\uFFFD.duckdb");
        var export = Path.Combine(_directory, "people" + '\uDE00' + ".json");

        var open = await Assert.ThrowsAsync<TableProException>(async () =>
        {
            await using var session = await _core.OpenFileAsync(new FileOpenOptions(lone, "duckdb", Create: true), cancellationToken);
        });
        var written = await Assert.ThrowsAsync<TableProException>(() => _core.Library.ExportAsync(export));

        Assert.Equal("file.not_text", open.Code);
        Assert.Equal(lone, open.Error.Path);
        Assert.Equal("file.not_text", written.Code);
        Assert.False(File.Exists(replaced));
        Assert.False(File.Exists(Path.Combine(_directory, "people\uFFFD.json")));
    }

    [Fact]
    public async Task ASavedDuckDbConnectionReadsAnotherFileOnlyOnceAllowed()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var database = Path.Combine(_directory, "shop.duckdb");
        var csv = Path.Combine(_directory, "rates.csv");
        await File.WriteAllTextAsync(csv, "code,rate\nVND,25000\n", cancellationToken);
        var made = await _core.OpenFileAsync(new FileOpenOptions(database, "duckdb", Create: true), cancellationToken);
        await made.DisposeAsync();

        var saved = await _core.Library.SaveAsync(
            new SavedConnection(null, "Shop", "duckdb", string.Empty, 0, database, string.Empty, TlsSettings.Disabled),
            ConnectionSecrets.None);
        var refused = Assert.IsType<QueryOutcome.Failed>(await ReadAsync(saved, csv, cancellationToken));
        var other = await _core.Library.AllowFileAccessAsync(saved.Id!.Value, csv);
        var allowed = await _core.Library.AllowFileAccessAsync(saved.Id!.Value, database);
        Assert.NotNull(allowed);
        var read = await ReadAsync(allowed, csv, cancellationToken);

        Assert.False(saved.AllowsFileAccess);
        Assert.Contains("driver.file_access_off", refused.Error.Codes);
        Assert.Equal("rates.csv", Path.GetFileName(refused.Error.Path));
        Assert.Null(other);
        Assert.True(allowed.AllowsFileAccess);
        Assert.IsType<QueryOutcome.Completed>(read);
    }

    [Fact]
    public async Task ASessionSaysHowItOpenedItsFileWhateverIsSavedSince()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var database = Path.Combine(_directory, "shop.duckdb");
        var made = await _core.OpenFileAsync(new FileOpenOptions(database, "duckdb", Create: true), cancellationToken);
        await made.DisposeAsync();
        var saved = await _core.Library.SaveAsync(
            new SavedConnection(null, "Shop", "duckdb", string.Empty, 0, database, string.Empty, TlsSettings.Disabled)
            {
                AllowsFileAccess = true,
            },
            ConnectionSecrets.None);

        await using var session = await _core.ConnectAsync(saved.Id!.Value, cancellationToken: cancellationToken);
        await _core.Library.SaveAsync(saved with { AllowsFileAccess = false }, ConnectionSecrets.None);
        var before = session.SafeMode;
        session.SetSafeMode(SafeMode.ConfirmWrites);

        Assert.Equal(database, session.FilePath);
        Assert.True(session.AllowsFileAccess);
        Assert.Equal((SafeMode.Off, SafeMode.ConfirmWrites), (before, session.SafeMode));
    }

    [Fact]
    public async Task AnEditLeftOnItsFileKeepsOneThatMovedAndIsRefusedAccessForIt()
    {
        var shown = await _core.Library.SaveAsync(
            new SavedConnection(
                null, "Shop", "duckdb", string.Empty, 0, Path.Combine(_directory, "shop.duckdb"), string.Empty,
                TlsSettings.Disabled),
            ConnectionSecrets.None);
        var moved = await _core.Library.SaveAsync(
            shown with { Database = Path.Combine(_directory, "moved.duckdb"), AllowsFileAccess = true },
            ConnectionSecrets.None);
        var form = shown with { Name = "Store", AllowsFileAccess = null, EditedFrom = shown.Database };

        var renamed = await _core.Library.SaveAsync(form, ConnectionSecrets.None);
        var refused = await Assert.ThrowsAsync<TableProException>(
            () => _core.Library.SaveAsync(form with { AllowsFileAccess = true }, ConnectionSecrets.None));

        Assert.Equal(("Store", moved.Database), (renamed.Name, renamed.Database));
        Assert.True(renamed.AllowsFileAccess);
        Assert.Null(renamed.EditedFrom);
        Assert.Equal("storage.connection_file_moved", refused.Code);
    }

    [Fact]
    public async Task OnlyDuckDbOffersTheChoice()
    {
        var sqlite = await _core.Library.SaveAsync(
            new SavedConnection(
                null, "App", "sqlite", string.Empty, 0, Path.Combine(_directory, "app.sqlite"), string.Empty,
                TlsSettings.Disabled)
            {
                AllowsFileAccess = true,
            },
            ConnectionSecrets.None);

        Assert.Equal(["duckdb"], _core.Engines.Where(engine => engine.OffersFileAccess).Select(engine => engine.Id));
        Assert.Null(sqlite.AllowsFileAccess);
    }

    private async Task<QueryOutcome> ReadAsync(SavedConnection connection, string csv, CancellationToken cancellationToken)
    {
        await using var session = await _core.ConnectAsync(connection.Id!.Value, cancellationToken: cancellationToken);
        await using var editor = await session.OpenEditorAsync(cancellationToken);
        using var run = editor.Run(
            $"SELECT * FROM read_csv('{csv.Replace("'", "''", StringComparison.Ordinal)}')",
            cancellationToken: cancellationToken);
        return await run.Completion;
    }
}
