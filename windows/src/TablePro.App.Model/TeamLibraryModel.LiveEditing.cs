using TablePro.Interop;

namespace TablePro.App.Model;

// What editing a vault's query together (core ADR 0164) needs from the library.
public sealed partial class TeamLibraryModel
{
    private HashSet<string> _liveVaults = new(StringComparer.Ordinal);

    // Text typed together that never reached the others and can't go out from here any more. The core keeps it until the
    // person moves or discards it.
    public IReadOnlyList<UnsentLiveText> KeptLiveTexts { get; private set; } = [];

    // False for every vault while the server has no live editing.
    public bool CanEditTogether(string vault) => _liveVaults.Contains(vault);

    // Not while it isn't known: the library is read again after a sign-in, and a read can fail.
    public bool HasLost(string vault) => _owner is not null && LoadFailure is null && Team(vault) is null;

    public bool HasLiveEditing => _liveVaults.Count > 0;

    public Task<ITeamCalls> GetCallsAsync() => _calls();

    // Null once it's gone; else why not.
    public async Task<CoreError?> DiscardLiveTextAsync(UnsentLiveText kept)
    {
        ArgumentNullException.ThrowIfNull(kept);
        var epoch = _epoch;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            if (epoch != _epoch)
            {
                return KeyErrors.Changed;
            }

            await calls.DiscardLiveTextAsync(kept.Vault, kept.QueryId).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return error;
        }

        if (epoch == _epoch)
        {
            KeptLiveTexts = [.. KeptLiveTexts.Where(each => each != kept)];
            Changed?.Invoke(this, EventArgs.Empty);
        }

        return null;
    }

    // Without an answer what showed stays. Live editing never fails the library's read.
    private async Task<IReadOnlyList<UnsentLiveText>> ReadKeptLiveTextsAsync(ITeamCalls calls)
    {
        try
        {
            var unsent = await calls.GetUnsentLiveTextsAsync().ConfigureAwait(true);
            return [.. unsent.Where(text => text.Blocked is not null)];
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            return KeptLiveTexts;
        }
    }

    private static bool AllowsLiveEditing(ITeamCalls calls, string vault)
    {
        try
        {
            return calls.CanEditTogether(vault);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            return false;
        }
    }

    private void ForgetLive()
    {
        _liveVaults = new HashSet<string>(StringComparer.Ordinal);
        KeptLiveTexts = [];
    }
}
