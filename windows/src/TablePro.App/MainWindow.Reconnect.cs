using TablePro.App.ConnectionForm;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Connecting again after a change, in every window that shares the connection or its file.
public sealed partial class MainWindow
{
    // The connection's other databases connect again with what was saved too, each keeping its database and its tabs.
    private async Task ReconnectDatabasesAsync(SavedConnection saved, List<OpenConnection> asked)
    {
        var databases = _open
            .Where(item => item.Matches(saved.Id, null)
                && item.Database is not null
                && !asked.Contains(item)
                && item.State is ConnectionState.Connected or ConnectionState.Failed)
            .ToList();
        foreach (var each in databases)
        {
            if (!await LetGoAsync(each, offerSave: saved.SafeMode != SafeMode.ReadOnly))
            {
                ShowChangesOnConnect(each, saved);
                continue;
            }

            await each.ConnectAsync();
        }

        // A question above brought a database forward; the connection the user connected comes back to the front.
        if (databases.Count > 0
            && _open.FirstOrDefault(item => item.Matches(saved.Id, null) && item.Database is null) is { } own)
        {
            Select(own);
        }
    }

    // DuckDB holds a file open one way for the whole app, with or without access to other files and read only or not.
    private bool OpensOneWay(SavedConnection saved) => _workbench.Engine(saved.EngineId) is { OffersFileAccess: true };

    // Any other change leaves the windows that share the file alone, with their temporary tables and their runs.
    private bool IsHeldAnotherWay(SavedConnection saved) =>
        OpensOneWay(saved) && OpenElsewhere(saved, concerned: _ => false) is not null;

    private async Task FollowOneWayAsync(FormResult result)
    {
        var saved = result.Saved;
        if (!await ReopenTogetherAsync(saved) || !result.Connect)
        {
            return;
        }

        if (_open.FirstOrDefault(item => item.Matches(saved.Id, null) && item.Database is null) is { } own)
        {
            Select(own);
        }
        else
        {
            Connect(saved);
        }
    }

    // Every window lets go of the file before any opens it again, or none does.
    private async Task<bool> ReopenTogetherAsync(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        bool Concerned(OpenConnection open) => open.Matches(saved.Id, null);

        // A question another window still asks, as Save does about its statements, is answered before its tabs can go.
        if (_checkingClose
            || windows.Any(window => window._open.Any(Concerned) && WindowDialogs.IsOpen(window.Content.XamlRoot)))
        {
            ShowChangesOnConnect(saved);
            return false;
        }

        List<OpenConnection> holding;
        _checkingClose = true;
        RefreshTabTransfers();
        try
        {
            DropSpare();
            if (OpenElsewhere(saved, Concerned) is { } other)
            {
                Activate();
                ShowChangesOnConnect(saved);
                await AppLinkDialogs.TellAsync(
                    Root,
                    Strings.Format("DatabaseOpenElsewhereTitle", other.Title),
                    Strings.Format("DatabaseOpenElsewhereText", other.Title));
                return false;
            }

            if (!await ConfirmTabsAsync(windows, [], Concerned, offerSave: saved.SafeMode != SafeMode.ReadOnly))
            {
                ShowChangesOnConnect(saved);
                return false;
            }

            holding = [.. windows
                .SelectMany(window => window._open)
                .Where(open => Concerned(open) && open.State != ConnectionState.NotConnected)];
            foreach (var open in holding)
            {
                await open.DisconnectAsync(keepTabs: true);
            }
        }
        finally
        {
            _checkingClose = false;
            RefreshTabTransfers();
        }

        SessionChanged();
        foreach (var open in holding)
        {
            // A window can close while another connects.
            if (AllWindows.Any(window => !window._closing && window._open.Contains(open)))
            {
                await open.ConnectAsync();
            }
        }

        return true;
    }

    // The workspace file access was asked from becomes the connection saved for it, in each window it is open in.
    private List<OpenConnection> OpenedAlone(SavedConnection saved, OpenConnection allowing)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        var all = windows.SelectMany(window => window._open).ToList();
        if (saved.AllowsFileAccess != true || all.Any(open => open.Matches(saved.Id, null)))
        {
            return [];
        }

        var wanted = FileHold.Of(saved);
        return [.. all.Where(open => open.ConnectionId is null && open.IsSame(allowing.Origin) && RunsOnlyOn(open))];

        // One tab on another file would send its statements to this one once the workspace reconnects.
        bool RunsOnlyOn(OpenConnection open) =>
            HoldsOf(open, saved).ToList() is { Count: > 0 } holds && holds.TrueForAll(wanted.IsOf);
    }

    // A workspace, but for those the caller reconnects, that holds the file open a way the connection does not.
    private OpenConnection? OpenElsewhere(SavedConnection saved, Func<OpenConnection, bool> concerned)
    {
        var wanted = FileHold.Of(saved);
        List<MainWindow> windows = [this, .. _tabWindows];
        return windows.SelectMany(window => window._open)
            .FirstOrDefault(open => !concerned(open) && HoldsOf(open, saved).Any(hold => hold.KeepsOut(wanted)));
    }

    private static IEnumerable<FileHold> HoldsOf(OpenConnection open, SavedConnection saved) =>
        open.View.Sessions
            .Where(session => session.EngineId == saved.EngineId)
            .Select(FileHold.Of)
            .OfType<FileHold>();

    private bool OpensDifferently(OpenConnection open, SavedConnection saved) =>
        OpensOneWay(saved) && HoldsOf(open, saved).Any(hold => !hold.IsAs(FileHold.Of(saved)));

    private void ShowOpenDifferently(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        foreach (var open in windows.SelectMany(window => window._open)
            .Where(open => open.Matches(saved.Id, null) && OpensDifferently(open, saved)))
        {
            ShowChangesOnConnect(open, saved);
        }
    }

    // Reconnecting one window alone would find the file still held the old way by another.
    private async Task<SavedConnection?> SavedToReopenAsync(OpenConnection open)
    {
        if (open.ConnectionId is not { } id)
        {
            return null;
        }

        try
        {
            var saved = (await _workbench.Library.GetSnapshotAsync()).Connections
                .FirstOrDefault(connection => connection.Id == id);
            return saved is not null && IsHeldAnotherWay(saved) ? saved : null;
        }
        catch (TableProException)
        {
            // The connect reads the library again and words what failed.
            return null;
        }
    }

    private void ShowChangesOnConnect(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        foreach (var open in windows.SelectMany(window => window._open)
            .Where(open => open.Session is not null && open.Matches(saved.Id, null)))
        {
            ShowChangesOnConnect(open, saved);
        }
    }

    // The core read the saved connection as each connect under way began, in every window.
    private void RestartConnects(SavedConnection saved)
    {
        List<MainWindow> windows = [this, .. _tabWindows];
        var matching = windows.SelectMany(window => window._open).Where(item => item.Matches(saved.Id, null));
        foreach (var each in matching.ToList())
        {
            _ = each.RestartConnectAsync();
        }
    }

    // A saved level reaches every window's open sessions of the connection at once, as on Linux. Read only is set
    // as a connection opens, so the sessions a change crosses it on come back, for a reconnect.
    private List<(MainWindow Window, OpenConnection Open)> SetSafeMode(SavedConnection saved)
    {
        var crossed = new List<(MainWindow Window, OpenConnection Open)>();
        List<MainWindow> windows = [this, .. _tabWindows];
        foreach (var window in windows)
        {
            foreach (var each in window._open.Where(item => item.Matches(saved.Id, null)))
            {
                var kept = each.View.Sessions.Where(session => !session.SetSafeMode(saved.SafeMode)).ToList();
                if (kept.Count == 0)
                {
                    if (!OpensDifferently(each, saved))
                    {
                        each.View.HideChangesOnConnect();
                    }

                    continue;
                }

                // Until a new connection opens read only, every write on this one is asked about.
                if (saved.SafeMode == SafeMode.ReadOnly)
                {
                    foreach (var session in kept)
                    {
                        _ = session.SetSafeMode(SafeMode.ConfirmWrites);
                    }
                }

                crossed.Add((window, each));
            }
        }

        return crossed;
    }

    private static async Task ReconnectCrossedAsync(List<(MainWindow Window, OpenConnection Open)> crossed, SavedConnection saved)
    {
        foreach (var (window, each) in crossed)
        {
            if (each.State != ConnectionState.Connected)
            {
                continue;
            }

            // Pending edits are not written on a connection the user is making read only.
            if (await window.LetGoAsync(each, offerSave: saved.SafeMode != SafeMode.ReadOnly))
            {
                await each.ConnectAsync();
            }
            else
            {
                ShowChangesOnConnect(each, saved);
            }
        }
    }

    private static void ShowChangesOnConnect(OpenConnection open, SavedConnection saved)
    {
        var writable = open.View.Sessions.Where(session => !session.IsReadOnly).ToList();
        open.View.ShowChangesOnConnect(
            saved.SafeMode == SafeMode.ReadOnly
            && writable.Count > 0
            && writable.TrueForAll(session => session.SafeMode == SafeMode.ConfirmWrites));
    }

    // Nothing is edited from the first question until the workspace let go, or the edit would go unasked.
    private async Task<bool> LetGoAsync(
        OpenConnection open, bool offerSave = true, bool keepTabs = true, Action? leaving = null)
    {
        open.View.HoldEditing(open, held: true);
        try
        {
            if (!await ConfirmDisconnectAsync(open, offerSave))
            {
                return false;
            }

            _primary.DropSpare();
            leaving?.Invoke();
            await open.DisconnectAsync(keepTabs);
            return true;
        }
        finally
        {
            open.View.HoldEditing(open, held: false);
        }
    }

    // Disconnecting ends each tab's own connection and its pending edits, so both are asked about first, as closing a
    // tab asks. The connection shows first, since the question names one of its tabs.
    private async Task<bool> ConfirmDisconnectAsync(OpenConnection open, bool offerSave = true)
    {
        var confirmed = new HashSet<IWorkspaceTab>();
        if (!open.View.HasUnconfirmed(confirmed))
        {
            return true;
        }

        Activate();
        if (IsPrimary)
        {
            Select(open);
        }
        else
        {
            Show(open);
        }

        return await open.View.ConfirmCloseAsync(confirmed, offerSave);
    }

    private async Task ReconnectAsync(OpenConnection open)
    {
        if (await _primary.SavedToReopenAsync(open) is { } saved)
        {
            await _primary.ReopenTogetherAsync(saved);
            return;
        }

        if (await LetGoAsync(open))
        {
            await open.ConnectAsync(byPerson: true);
        }
    }
}
