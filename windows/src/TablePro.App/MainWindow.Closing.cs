using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.ConnectionForm;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Closing a window and ending the app.
public sealed partial class MainWindow
{
    private void OnClosing(AppWindow sender, AppWindowClosingEventArgs args)
    {
        if (_closing)
        {
            return;
        }

        args.Cancel = true;
        if (!_isSpare)
        {
            DispatcherQueue.TryEnqueue(async () => await RequestCloseAsync());
        }
    }

    // afterShutDown runs once the session is saved and every connection closed, before the primary window closes.
    private async Task RequestCloseAsync(bool askAboutRunning = true, Func<Task>? afterShutDown = null)
    {
        if (_primary._checkingClose || _closing)
        {
            return;
        }

        var windows = IsPrimary ? AllWindows.ToList() : [this];
        if (windows.Any(window => WindowDialogs.IsOpen(window.Content.XamlRoot)))
        {
            return;
        }

        // The forms belong to the primary window, so closing a tab window leaves them.
        IEnumerable<ConnectionFormWindow> Forms() => IsPrimary ? _forms.Values : [];
        if (Forms().FirstOrDefault(form => form.AsksSomethingElse) is { } asking)
        {
            asking.Activate();
            return;
        }

        _primary._checkingClose = true;
        RefreshTabTransfers();
        try
        {
            var confirmed = new HashSet<IWorkspaceTab>();
            // Apart from confirmed, so a run that ends during the question and leaves a transaction open is asked about.
            var stopped = new HashSet<IWorkspaceTab>();
            while (true)
            {
                if (!await UnsavedForms.ConfirmAsync(Forms))
                {
                    return;
                }

                if (!await ConfirmTabsAsync(windows, confirmed))
                {
                    return;
                }

                // A tab whose transaction was confirmed is not asked again: that question says its work goes with it.
                var running = askAboutRunning ? RunningQueries(windows, confirmed, stopped) : [];
                if (running.Count == 0)
                {
                    // A form can be edited while a tab's question is open.
                    if (Forms().Any(form => form.HasUnsavedEdits))
                    {
                        continue;
                    }

                    break;
                }

                if (!await ConfirmStopRunningAsync(running))
                {
                    return;
                }

                stopped.UnionWith(running.Select(each => each.Tab));
            }

            if (IsPrimary)
            {
                await ShutDownAsync(keepFolder: afterShutDown is not null);
                if (afterShutDown is not null)
                {
                    await afterShutDown();
                }
            }
            else
            {
                HandTabsToPrimary();
            }

            CloseForGood();
        }
        finally
        {
            _primary._checkingClose = false;
            RefreshTabTransfers();
        }
    }

    // Held transactions and unsaved changes, tab by tab in every window; a save chosen there runs before the close.
    private static async Task<bool> ConfirmTabsAsync(
        List<MainWindow> windows,
        HashSet<IWorkspaceTab> confirmed,
        Func<OpenConnection, bool>? only = null,
        bool offerSave = true)
    {
        bool Asks(OpenConnection open) => only?.Invoke(open) != false && open.View.HasUnconfirmed(confirmed);

        while (windows.SelectMany(window => window._open).Any(Asks))
        {
            foreach (var window in windows)
            {
                foreach (var open in window._open.Where(Asks).ToList())
                {
                    window.Activate();
                    if (window.IsPrimary)
                    {
                        window.Select(open);
                    }
                    else
                    {
                        window.Show(open);
                    }

                    if (!await open.View.ConfirmCloseAsync(confirmed, offerSave))
                    {
                        return false;
                    }
                }
            }
        }

        return true;
    }

    private static List<(string Connection, IWorkspaceTab Tab)> RunningQueries(
        List<MainWindow> windows, HashSet<IWorkspaceTab> confirmed, HashSet<IWorkspaceTab> stopped) =>
        [.. windows.SelectMany(window => window._open)
            .SelectMany(open => open.View.RunningQueries()
                .Where(tab => !confirmed.Contains(tab) && !stopped.Contains(tab))
                .Select(tab => (Connection: open.Title, Tab: tab)))];

    // One question for every query still running, as the macOS app asks before it quits; Cancel keeps every window.
    private async Task<bool> ConfirmStopRunningAsync(List<(string Connection, IWorkspaceTab Tab)> running)
    {
        Activate();
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock
        {
            Text = Strings.Plural("CloseRunningRollsBack", running.Count, running.Count),
            TextWrapping = TextWrapping.Wrap,
        });
        var tabs = new TextBlock
        {
            Text = string.Join("\n", running.Select(each => Strings.Format("CloseRunningTab", each.Tab.Title, each.Connection))),
            TextWrapping = TextWrapping.Wrap,
        };
        AutomationProperties.SetAutomationId(tabs, "CloseRunningTabs");
        content.Children.Add(tabs);
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = Strings.Plural("CloseRunningTitle", running.Count, running.Count),
            Content = content,
            PrimaryButtonText = Strings.Get("CloseRunningButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, Root) == ContentDialogResult.Primary;
    }

    // A tab window's tabs close with it, so the primary reopens them as it reopens a tab closed there.
    private void HandTabsToPrimary()
    {
        foreach (var open in _open)
        {
            var tabs = open.Snapshot().Tabs;
            if (tabs.Count > 0
                && _primary._open.FirstOrDefault(each => each.IsSame(open.Origin)) is { } home)
            {
                home.View.KeepClosed(tabs);
            }
        }
    }

    private void RefreshTabTransfers()
    {
        foreach (var window in _primary.AllWindows.Where(window => !window._closing))
        {
            foreach (var open in window._open)
            {
                open.View.UpdateTearOut();
                open.View.HoldEditing(_primary, _primary._checkingClose);
            }

            window.UpdateCommands();
        }
    }

    // Window.Close raises no AppWindow.Closing, so Exit runs this itself before it closes the primary.
    // keepFolder holds the data folder past the shutdown, so a launch meanwhile hands over to this ending app.
    private async Task ShutDownAsync(bool keepFolder = false)
    {
        if (_closing)
        {
            return;
        }

        _closing = true;
        _saveTimer?.Stop();
        foreach (var form in _forms.Values.ToList())
        {
            form.Close();
        }

        // Before any tab closes, since a closed tab is no longer in what the session lists; its work was asked about.
        _ = _saves?.Save(SessionSnapshot(withWork: false), last: true);
        _workbench.SaveUnsavedSettings();
        if (!keepFolder)
        {
            SessionSaved?.Invoke(this, EventArgs.Empty);
        }

        DropSpare();
        var windows = AllWindows.ToList();
        foreach (var window in windows)
        {
            window.AppWindow.Hide();
        }

        var usageDataSent = _workbench.CloseUsageDataAsync();
        await CloseConnectionsAsync(windows);
        await CloseSyncAsync();
        await _workbench.FinishAccountRefreshAsync();
        await usageDataSent;
        foreach (var window in _tabWindows.ToList())
        {
            window.CloseForGood();
        }
    }

    // A pass the quit woke, as the settings save does, may be inside a commit, which the exit would cut (E2E F2).
    private async Task CloseSyncAsync()
    {
        try
        {
            await _workbench.CloseSyncAsync().WaitAsync(CloseLimit).ConfigureAwait(true);
        }
        catch (TimeoutException)
        {
            // The process ends a close still running.
        }
    }

    // Each tab stops its run and closes its own connection, so a server ends them as a disconnect, not a dropped link.
    private static async Task CloseConnectionsAsync(List<MainWindow> windows)
    {
        var closing = windows.SelectMany(window => window._open).Select(open => open.DisconnectAsync()).ToList();
        try
        {
            await Task.WhenAll(closing).WaitAsync(CloseLimit).ConfigureAwait(true);
        }
        catch (TimeoutException)
        {
            // The process ends the connections still closing.
        }
        catch (TableProException)
        {
            // A connection that could not close cleanly ends with the process.
        }
    }

    private void OnClosed(object sender, WindowEventArgs args)
    {
        WindowDialogs.Dismiss(Content.XamlRoot);
        Try.Keep(Content.XamlRoot);
        _workbench.SettingsChanged -= OnSettingsChanged;
        _workbench.LibraryChanged -= OnLibraryChanged;
        _workbench.LibraryPulled -= OnLibraryChanged;
        _workbench.TeamLibraryChanged -= OnTeamLibraryChanged;
        _workbench.TeamVaults.Changed -= OnVaultsChanged;
        _workbench.ProjectChanged -= OnProjectChanged;
        _workbench.ScopeChanged -= OnProjectChanged;
        _workbench.ScopeReadFailed -= OnScopeReadFailed;
        _workbench.RecentFilesChanged -= OnRecentFilesChanged;
        _workbench.TeamLibraryOwners.Discarded -= OnTeamLibraryDiscarded;
        _workbench.AccountChanged -= OnAccountChanged;
        if (IsPrimary)
        {
            return;
        }

        _primary._tabWindows.Remove(this);
        if (ReferenceEquals(_primary._spare, this))
        {
            _primary._spare = null;
        }
        else if (_primary._spare is { _front.Session: { } held }
            && _open.Any(open => ReferenceEquals(open.Session, held)))
        {
            // The hidden spare adopted this window's session on a press on one of its tabs, and would keep it open.
            _primary.DropSpare();
        }

        _primary.SessionChanged();
        _primary._sessionEnd?.Update();
        foreach (var open in _open)
        {
            _ = open.DisconnectAsync();
        }
    }
}
