namespace TablePro.Interop.Tests;

// SQLCipher files through the calls the app makes. The SQLite that comes with macOS reads none, so there the tests skip.
public sealed class EncryptedFileTests : IDisposable
{
    private const string Key = "correct horse";

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-encrypted-").FullName;
    private readonly MemorySecretStore _secrets = new();
    private readonly TableProCore _core;

    public EncryptedFileTests() => _core = TableProCore.Create(
        new HostConfiguration("test", Path.Combine(_directory, "library")), _secrets);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    private string Notes => Path.Combine(_directory, "notes.db");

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

    [Fact]
    public void OnlySqliteOffersAKeyForItsFiles()
    {
        var offered = _core.Engines.Where(engine => engine.OpensEncryptedFiles).Select(engine => engine.Id);

        if (OperatingSystem.IsMacOS())
        {
            Assert.All(offered, id => Assert.Equal("sqlite", id));
        }
        else
        {
            Assert.Equal(["sqlite"], offered);
        }
    }

    [Fact]
    public async Task AFileMadeWithAKeyIsEncryptedAndOpensOnlyWithIt()
    {
        SkipWithoutEncryption();
        await MakeAsync(Key);

        var missing = await Assert.ThrowsAsync<TableProException>(() => OpenAsync(key: null));
        var wrong = await Assert.ThrowsAsync<TableProException>(() => OpenAsync("battery staple"));
        await using var session = await OpenAsync(Key);

        Assert.Equal("driver.file_key_required", missing.Code);
        Assert.Equal("driver.file_key_refused", wrong.Code);
        Assert.Equal("notes.db", Path.GetFileName(missing.Error.Path));
        Assert.Equal("notes.db", Path.GetFileName(wrong.Error.Path));
        Assert.DoesNotContain("battery", wrong.ToString() + wrong.Error, StringComparison.Ordinal);
        Assert.Empty(session.Warnings);
        Assert.Contains(
            await session.RefreshObjectsAsync(ObjectScope.DefaultSchema, Cancellation), item => item.Name == "notes");
        Assert.NotEqual("SQLite format 3"u8.ToArray(), (await ReadAsync(Notes))[..15]);
    }

    [Fact]
    public async Task AKeyForAFileWithoutEncryptionOpensItWithAWarning()
    {
        SkipWithoutEncryption();
        await MakeAsync(key: null);

        await using var session = await OpenAsync(Key);
        var tested = await _core.TestConnectionAsync(Saved(), new ConnectionSecrets(Key), null, Cancellation);
        var testedWithout = await _core.TestConnectionAsync(Saved(), ConnectionSecrets.None, null, Cancellation);

        Assert.Equal([new ConnectionWarning.EncryptionKeyNotUsed()], session.Warnings);
        Assert.Equal([new ConnectionWarning.EncryptionKeyNotUsed()], tested);
        Assert.Empty(testedWithout);
    }

    // As the form's New file does: the file is made with the key, then its saved connection opens it with the stored one.
    [Fact]
    public async Task AFileMadeFromTheFormIsEncryptedFromItsFirstTable()
    {
        SkipWithoutEncryption();
        var made = await _core.OpenFileAsync(new FileOpenOptions(Notes, "sqlite", Create: true, Key: Key), Cancellation);
        await made.DisposeAsync();
        var saved = await _core.Library.SaveAsync(Saved(), new ConnectionSecrets(Key));

        await using (var session = await _core.ConnectAsync(saved.Id!.Value, cancellationToken: Cancellation))
        {
            Assert.Empty(session.Warnings);
            await RunAsync(session, "CREATE TABLE notes (body TEXT)");
        }

        var refused = await Assert.ThrowsAsync<TableProException>(() => OpenAsync(key: null));
        Assert.Equal("driver.file_key_required", refused.Code);
    }

    [Fact]
    public async Task ASavedConnectionKeepsTheKeyThatOpenedItsFileOverOneThatDoesNot()
    {
        SkipWithoutEncryption();
        await MakeAsync(Key);
        var saved = await _core.Library.SaveAsync(Saved(), new ConnectionSecrets("battery staple"));
        var id = saved.Id!.Value;
        var wrong = new ConnectionSecrets("staple battery");
        var right = new ConnectionSecrets(Key);

        var stored = await Assert.ThrowsAsync<TableProException>(
            () => _core.ConnectAsync(id, cancellationToken: Cancellation));
        await Assert.ThrowsAsync<TableProException>(
            () => _core.ConnectAsync(id, wrong, keep: wrong, cancellationToken: Cancellation));
        var afterWrong = _secrets.Load(id, SecretKind.DatabasePassword);
        await (await _core.ConnectAsync(id, right, keep: right, cancellationToken: Cancellation)).DisposeAsync();

        Assert.Equal("driver.file_key_refused", stored.Code);
        Assert.Equal("battery staple", afterWrong);
        Assert.Equal(Key, _secrets.Load(id, SecretKind.DatabasePassword));
        await (await _core.ConnectAsync(id, cancellationToken: Cancellation)).DisposeAsync();
    }

    [Fact]
    public void AKeyNeverShowsInTheOptionsText()
    {
        var shown = new FileOpenOptions("/data/notes.db", "sqlite", Key: Key).ToString();

        Assert.DoesNotContain(Key, shown, StringComparison.Ordinal);
        Assert.Contains("Path = /data/notes.db", shown, StringComparison.Ordinal);
        Assert.Contains("Key = [REDACTED]", shown, StringComparison.Ordinal);
    }

    private void SkipWithoutEncryption() => Assert.SkipUnless(
        _core.Engines.Any(engine => engine.OpensEncryptedFiles), "This build's SQLite reads no encrypted files.");

    private SavedConnection Saved() =>
        new(null, "Notes", "sqlite", string.Empty, 0, Notes, string.Empty, TlsSettings.Disabled);

    // As Explorer hands a file over: nothing names its engine.
    private Task<DatabaseSession> OpenAsync(string? key) =>
        _core.OpenFileAsync(new FileOpenOptions(Notes, Key: key), Cancellation);

    private async Task MakeAsync(string? key)
    {
        await using var session = await _core.OpenFileAsync(
            new FileOpenOptions(Notes, "sqlite", Create: true, Key: key), Cancellation);
        await RunAsync(session, "CREATE TABLE notes (body TEXT)");
    }

    private static async Task RunAsync(DatabaseSession session, string sql)
    {
        await using var editor = await session.OpenEditorAsync(Cancellation);
        using var run = editor.Run(sql, cancellationToken: Cancellation);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
    }

    // The core's threads can hold the file open for a moment after its session is closed.
    private static async Task<byte[]> ReadAsync(string path)
    {
        await using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        using var bytes = new MemoryStream();
        await file.CopyToAsync(bytes, Cancellation);
        return bytes.ToArray();
    }
}
