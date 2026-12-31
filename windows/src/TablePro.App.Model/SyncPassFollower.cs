using TablePro.Interop;

namespace TablePro.App.Model;

// A sync pass writes the core's stores, and nothing the app did says so. After each pass that ended, failed ones too,
// what shows a store reads it again: the connection library only when its file changed, the history each time, since
// its list tells whether anything is new. The saved queries follow TeamLibraryModel, and settings come through
// SyncSettingsHost.
public sealed class SyncPassFollower(
    Func<DateTimeOffset?> lastPass,
    Func<Task<string?>> readLibraryDigest,
    Action libraryPulled,
    Action historyPulled)
{
    private DateTimeOffset? _pass;
    private string? _library;
    private bool _again;

    // The reads asked for so far.
    public Task Reading { get; private set; } = Task.CompletedTask;

    // On the UI thread, after each change of the sync status.
    public void Follow()
    {
        if (lastPass() is not { } pass || pass == _pass)
        {
            return;
        }

        _pass = pass;
        _again = true;
        if (Reading.IsCompleted)
        {
            Reading = ReadAsync();
        }
    }

    // One read at a time; a pass that ends during one is read once it is done.
    private async Task ReadAsync()
    {
        while (_again)
        {
            _again = false;
            await ReadLibraryAsync().ConfigureAwait(true);
            historyPulled();
        }
    }

    private async Task ReadLibraryAsync()
    {
        string? digest;
        try
        {
            digest = await readLibraryDigest().ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // The next pass reads it again.
            return;
        }
        catch (ObjectDisposedException)
        {
            // The app is closing.
            return;
        }

        // No digest before the library has a file.
        if (digest is not null && digest != _library)
        {
            _library = digest;
            libraryPulled();
        }
    }
}
