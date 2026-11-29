using TablePro.Interop;

namespace TablePro.App.Model;

// The one account whose Team Library data this computer keeps (the macOS app's TeamLibrary.adopt). A sign-in by another
// account deletes what every other one left, as an involuntary sign-out leaves it, and names the edits the last one left
// unsent; the same account signing in again keeps its own. Everything runs on the UI thread.
public sealed class TeamLibraryOwners(Func<TeamLibraryOwner, Task> deleteOthers)
{
    private readonly Func<TeamLibraryOwner, Task> _deleteOthers =
        deleteOthers ?? throw new ArgumentNullException(nameof(deleteOthers));

    // Whose data is here, and its edits as last read.
    private TeamLibraryOwner? _owner;
    private IReadOnlyList<UnsentTeamEdit> _unsent = [];

    // The edits a sign-in by another account deleted before they were uploaded.
    public event EventHandler<IReadOnlyList<UnsentTeamEdit>>? Discarded;

    // Each status's owner, null while no sign-in holds. Null when nothing was to delete or the delete ran; else why not.
    public async Task<CoreError?> FollowAsync(TeamLibraryOwner? signedIn)
    {
        if (signedIn is null || signedIn == _owner)
        {
            return null;
        }

        var discarded = _owner is null ? [] : _unsent;
        _owner = signedIn;
        _unsent = [];
        try
        {
            await _deleteOthers(signedIn).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return error;
        }

        if (discarded.Count > 0)
        {
            Discarded?.Invoke(this, discarded);
        }

        return null;
    }

    // The edits the library read for the sign-in in front, so a later account's sign-in names what it deletes. The
    // library clears itself when the sign-in changes, so what it reads is always the adopted account's.
    public void Read(IReadOnlyList<UnsentTeamEdit> unsent)
    {
        ArgumentNullException.ThrowIfNull(unsent);
        if (_owner is not null)
        {
            _unsent = unsent;
        }
    }

    // Sign Out deleted owner's data once the person was asked, so nothing is left to name later.
    public void Deleted(TeamLibraryOwner owner)
    {
        ArgumentNullException.ThrowIfNull(owner);
        if (owner == _owner)
        {
            _owner = null;
            _unsent = [];
        }
    }
}
