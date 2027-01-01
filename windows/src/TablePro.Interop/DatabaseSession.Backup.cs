namespace TablePro.Interop;

public sealed partial class DatabaseSession
{
    // Copies the whole database file as it is at one moment, including its write-ahead log, to path. An encrypted
    // database keeps its key. The file at path is replaced once the copy is whole.
    public async Task BackUpFileAsync(string path, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        await CoreCall.RunAsync(token => Handle.BackUpFile(path, token), cancellationToken).ConfigureAwait(false);
    }

    // Replaces what the database holds with the backup file at path. Refused on a read-only connection, under a Safe
    // Mode that blocks writes, or for an engine without file restore.
    public async Task RestoreFromFileAsync(string path, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        await CoreCall.RunAsync(token => Handle.RestoreFromFile(path, token), cancellationToken).ConfigureAwait(false);
    }
}
