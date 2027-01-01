using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;

namespace TablePro.App;

// The pages beside the workspaces: the Connections page, Settings and its sub-pages, and the rail that picks them.
public sealed partial class MainWindow
{
    public void ShowSettings()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowSettings();
            return;
        }

        // Its item stays selected on a sub-page, so selecting it again would not lead back.
        if (Rail.IsPaneVisible && !ReferenceEquals(Rail.SelectedItem, Rail.SettingsItem))
        {
            Rail.SelectedItem = Rail.SettingsItem;
        }
        else
        {
            Show(Settings());
        }
    }

    // Settings on one of its pages; without one it opens on the page it last showed.
    public void ShowSettings(SettingsPage page)
    {
        ShowSettings();
        _primary.Settings().ShowPage(page);
    }

    // A sub-page of Settings: it leads back there, as Settings leads back to the Connections page.
    public void ShowKeyboardShortcuts()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowKeyboardShortcuts();
            return;
        }

        var page = _keyboard ??= new KeyboardShortcutsView(_workbench);
        page.Refresh();
        Show(page);
    }

    // A sub-page of Settings, as the keyboard shortcuts page is.
    public void ShowAccountKeys()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowAccountKeys();
            return;
        }

        var page = _keys ??= new AccountKeysView(_workbench);
        page.Refresh();
        Show(page);
    }

    // A sub-page of Settings, as the end-to-end encryption page is.
    public void ShowTeamKeys()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowTeamKeys();
            return;
        }

        var page = _teamKeys ??= new TeamKeysView(_workbench, this);
        page.Refresh();
        Show(page);
    }

    public void ShowVault(VaultTeam team, string vault)
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowVault(team, vault);
            return;
        }

        var page = _vault ??= new VaultView(_workbench, this);
        page.Open(team, vault);
        Show(page);
    }

    // A sub-page of Settings, as the end-to-end encryption page is; it leads back there once nothing waits.
    public void ShowSyncApprovals()
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.ShowSyncApprovals();
            return;
        }

        var page = _approvalsPage ??= new SyncApprovalsView(_workbench, LeaveSyncApprovals);
        page.Refresh();
        Show(page);
    }

    private void LeaveSyncApprovals()
    {
        if (Rail.Content is SyncApprovalsView)
        {
            Show(Settings());
        }
    }

    WindowId IWorkspaceHost.TearOutWindow(OpenConnection connection) => _primary.SpareFor(connection);

    private SettingsView Settings() => _settings ??= new SettingsView(_workbench, this);

    private void Show(UIElement page)
    {
        SetContent(page);
        Title = ReferenceEquals(page, _home) ? ProjectTitle() : Strings.Get("AppDisplayName");
        TitleBarTabs.Visibility = Visibility.Collapsed;
        TitleBarPlain.Visibility = Visibility.Visible;
        TitleBarAppName.Text = Title;
        ShowCue(null);
        UpdateCommands();
    }

    private void SetContent(UIElement page)
    {
        if (Rail.Content is WorkspaceView shown && !ReferenceEquals(shown, page))
        {
            shown.Leave();
        }

        // Any route away from the guide ends it, with nothing run; closing the window is quitting and writes nothing.
        if (_setup is { } setup && ReferenceEquals(Rail.Content, setup) && !ReferenceEquals(page, setup))
        {
            _setup = null;
            setup.Leave();
            setup.Dispose();
            _workbench.UpdateSettings(settings => settings with { SetupGuideSeen = true });
        }

        Rail.Content = page;
    }

    private void ShowHome()
    {
        if (_home is null)
        {
            _primary.Activate();
            _primary.ShowHome();
            return;
        }

        if (Rail.IsPaneVisible && !ReferenceEquals(Rail.SelectedItem, HomeItem))
        {
            Rail.SelectedItem = HomeItem;
        }
        else
        {
            Show(_home);
        }
    }

    private void UpdateRail()
    {
        if (_home is null)
        {
            return;
        }

        var visible = _open.Count > 0;
        Rail.IsPaneVisible = visible;
        _home.SetSettingsButtonVisible(!visible);
    }

    private void OnRailItemInvoked(NavigationView sender, NavigationViewItemInvokedEventArgs args)
    {
        if (args.IsSettingsInvoked
            && ReferenceEquals(Rail.SelectedItem, Rail.SettingsItem)
            && Rail.Content is not SettingsView)
        {
            Show(Settings());
        }
    }

    private void OnRailSelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (_home is null || _choosingRail)
        {
            return;
        }

        if (args.IsSettingsSelected)
        {
            Show(Settings());
        }
        else if (args.SelectedItem is NavigationViewItem { Tag: OpenConnection open })
        {
            Show(open);
        }
        else
        {
            Show(_home);
        }
    }
}
