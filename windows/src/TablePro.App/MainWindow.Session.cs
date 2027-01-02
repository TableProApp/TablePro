using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App;

// Writing session.json as the tabs change, and before an end Windows forces.
public sealed partial class MainWindow
{
    // A crash, a kill or a lost power then keeps what the tabs held a moment ago, not what the last exit saved.
    private void SessionChanged()
    {
        if (!IsPrimary)
        {
            _primary.SessionChanged();
            return;
        }

        // Started by the first change and not again until it fires, so steady typing still saves every SaveDelay.
        if (!_closing && _saveTimer is { IsRunning: false } timer)
        {
            timer.Start();
        }
    }

    private async Task SaveSessionInBackgroundAsync()
    {
        if (_closing || _saves is null || _saveTimer is null)
        {
            return;
        }

        var saved = await _saves.SaveInBackgroundAsync(SessionSnapshot(withWork: true));
        if (saved == SessionSave.Written)
        {
            _nextRetry = SaveDelay;
            if (!_saveTimer.IsRunning)
            {
                _saveTimer.Interval = SaveDelay;
            }
        }
        else if (saved == SessionSave.Refused && !_closing && !_saveTimer.IsRunning)
        {
            // Without a next change, the text the file refused would live only in memory until the exit.
            _saveTimer.Interval = _nextRetry;
            _nextRetry = TimeSpan.FromTicks(Math.Min(_nextRetry.Ticks * 2, LongestRetry.Ticks));
            _saveTimer.Start();
        }
    }

    // The app ends after an exception nothing caught, so what the tabs hold is written first.
    internal void SaveSessionBeforeCrash()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        try
        {
            _saveTimer?.Stop();
            _ = _saves.Save(SessionSnapshot(withWork: true), last: true);
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
        }
    }

    // Windows may end the process once this returns, and closes no window first.
    private void OnSessionEnding()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        _saveTimer?.Stop();
        _ = _saves.Save(SessionSnapshot(withWork: true), last: true);
        _workbench.SaveUnsavedSettings();
        // Restart Manager asks the app to end itself; at a sign-out the process may be gone before this runs.
        DispatcherQueue.TryEnqueue(async () =>
        {
            await ShutDownAsync();
            CloseForGood();
        });
    }

    // The saving tab's edits go in uncertain, so an end before its answer leaves Save blocked; a failure is logged.
    // True when the file has it now.
    private bool WriteSession()
    {
        if (_closing || _saves is null)
        {
            return false;
        }

        try
        {
            var saved = _saves.Save(SessionSnapshot(withWork: true));
            if (saved == SessionSave.Refused)
            {
                CrashLog.Write(new IOException("The session file refused a write that could not wait."));
                SessionChanged();
            }

            return saved == SessionSave.Written;
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
            return false;
        }
    }

    // A forced Restart Manager close ends the app with no WM_ENDSESSION after a FALSE, so the session is written first.
    private void OnSessionHeld()
    {
        if (_closing || _saves is null)
        {
            return;
        }

        _ = _saves.Save(SessionSnapshot(withWork: true));
        _workbench.SaveUnsavedSettings();
    }

    // A running query does not hold a sign-out: stopping it is the default the shutdown guidance asks for.
    private string? ShutdownBlockReason()
    {
        if (_closing)
        {
            return null;
        }

        var pending = AllWindows
            .SelectMany(window => window._open)
            .Aggregate(PendingWork.None, (all, open) => all.Combine(open.View.Pending()));
        return pending switch
        {
            { OutgrowsSession: true } => Strings.Get("ShutdownBlockedOutgrown"),
            { UnsavedChanges: true, HeldTransaction: true } => Strings.Get("ShutdownBlockedBoth"),
            { UnsavedChanges: true } => Strings.Get("ShutdownBlockedUnsaved"),
            { HeldTransaction: true } => Strings.Get("ShutdownBlockedTransaction"),
            _ => null,
        };
    }

    // withWork keeps the pending edits and held transactions a forced end would lose, for the relaunch to bring back.
    private SessionState SessionSnapshot(bool withWork)
    {
        var connections = _open.Select(open => Persisted(open.Snapshot(withWork))).ToList();
        var front = _front is null ? (connections.Count > 0 ? 0 : -1) : _open.IndexOf(_front);
        var windows = _tabWindows
            .Where(window => window._front is not null)
            .Select(window => new TabWindowState
            {
                Connection = Persisted(window._front!.Snapshot(withWork)),
                Placement = WindowInterop.Placement(window),
            })
            .Where(window => window.Connection.Tabs.Count > 0)
            .ToList();
        return new SessionState
        {
            Connections = connections,
            Front = front,
            Window = WindowInterop.Placement(this),
            ObjectPaneWidth = _workbench.ObjectPaneWidth,
            TabWindows = windows,
            RecentFiles = _workbench.RecentFiles.Paths,
        };
    }

    // Only session.json leaves definition tabs out; a reconnect and a tab window keep them.
    private static SessionConnection Persisted(SessionConnection connection)
    {
        var (tabs, selected) = SessionTabs.Persisted(connection.Tabs, connection.SelectedTab);
        return connection with { Tabs = tabs, SelectedTab = selected };
    }
}
