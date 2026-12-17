using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Terminal;
using TablePro.Terminal.Model;

namespace TablePro.App;

// Terminal tabs' commands, shown only while Settings has the terminal on (docs/decisions/0048-terminal-tabs.md).
public sealed partial class MainWindow
{
    private readonly Dictionary<MenuBarItem, string> _suspendedAccessKeys = [];

    bool IWorkspaceHost.IsInFront => FinishNotifications.IsInFront(AppWindow.Id);

    private void ShowTerminalCommands(WorkspaceView? workspace, ITabContent? tab)
    {
        var enabled = _workbench.Settings.TerminalEnabled;
        MenuNewTerminalTab.Visibility = enabled ? Visibility.Visible : Visibility.Collapsed;
        MenuNewTerminalTab.KeyboardAcceleratorTextOverride = Strings.Get("TerminalKeyNew");
        MenuNewTerminalTab.IsEnabled = workspace is { CanOpenTerminal: true };
        var offer = enabled ? workspace?.TerminalOffer : null;
        MenuOpenClient.Visibility = offer is null ? Visibility.Collapsed : Visibility.Visible;
        if (offer is not null)
        {
            // The client opens in the connection's own database, which the item names when there is one.
            MenuOpenClient.Text = workspace?.TerminalClientDatabase is { Length: > 0 } database
                ? Strings.Format("MenuOpenClientIn", TerminalLaunch.ClientName(offer), database)
                : Strings.Format("MenuOpenClient", TerminalLaunch.ClientName(offer));
        }

        // redis-cli runs no file, so the item goes with it.
        MenuRunFile.Visibility = offer is { RunsFiles: true } ? Visibility.Visible : Visibility.Collapsed;
        MenuRunFile.IsEnabled = tab is QueryTabView;
        if (offer is { RunsFiles: true })
        {
            MenuRunFile.Text = Strings.Format("MenuRunFile", TerminalLaunch.ClientName(offer));
        }

        var sshShell = enabled ? workspace?.SshShellOffer : null;
        MenuOpenSshShell.Visibility = sshShell is null ? Visibility.Collapsed : Visibility.Visible;
        if (sshShell is not null)
        {
            MenuOpenSshShell.Text = Strings.Format("MenuOpenSshShell", sshShell.Destination);
        }
    }

    // In a terminal Edit's items do what the terminal's own keys do, and say so.
    private void ShowTerminalEditCommands(ITabContent? tab)
    {
        var terminal = tab is TerminalTabView;
        if (terminal)
        {
            MenuPaste.IsEnabled = true;
            MenuFind.IsEnabled = true;
            MenuUndo.IsEnabled = false;
            MenuRedo.IsEnabled = false;
        }

        MenuCopy.KeyboardAcceleratorTextOverride = terminal ? Strings.Get("TerminalKeyCopy") : DisplaySettings.KeyLabel("copy");
        MenuPaste.KeyboardAcceleratorTextOverride = terminal ? Strings.Get("TerminalKeyPaste") : DisplaySettings.KeyLabel("paste");
        MenuSelectAll.KeyboardAcceleratorTextOverride =
            terminal ? Strings.Get("TerminalKeySelectAll") : DisplaySettings.KeyLabel("selectAll");
        MenuFind.KeyboardAcceleratorTextOverride = terminal ? Strings.Get("TerminalKeyFind") : DisplaySettings.KeyLabel("find");
    }

    // WinUI matches access keys before any element hears the key, so the menu bar's letters stand down while a terminal
    // has the keyboard and Alt+F reaches its program; they come back as focus lands anywhere else in the window.
    private void OnRootGotFocus(object sender, RoutedEventArgs e)
    {
        var terminal = e.OriginalSource is TablePro.Terminal.TerminalControl;
        if (terminal && _suspendedAccessKeys.Count == 0)
        {
            foreach (var item in AppMenuBar.Items)
            {
                _suspendedAccessKeys[item] = item.AccessKey;
                item.AccessKey = string.Empty;
            }
        }
        else if (!terminal && _suspendedAccessKeys.Count > 0)
        {
            foreach (var (item, key) in _suspendedAccessKeys)
            {
                item.AccessKey = key;
            }

            _suspendedAccessKeys.Clear();
        }
    }

    // WinUI takes no accelerator on the backquote key, so Ctrl with its scan code opens a terminal on every layout. It is
    // no keymap command: a key the user gave an editor command there is handled first and wins.
    private void OnRootKeyDown(object sender, KeyRoutedEventArgs e)
    {
        // Ctrl alone; the shifted chord stays free for other commands.
        var exact = Down(Windows.System.VirtualKey.Control) && !Down(Windows.System.VirtualKey.Menu)
            && !Down(Windows.System.VirtualKey.Shift) && !Down(Windows.System.VirtualKey.LeftWindows)
            && !Down(Windows.System.VirtualKey.RightWindows);
        if (exact && TerminalControl.KeyPlace(e).ScanCode == AppKeys.BackquoteScanCode && !e.KeyStatus.WasKeyDown
            && Workspace is { CanOpenTerminal: true } workspace)
        {
            workspace.NewTerminalTab();
            e.Handled = true;
        }
    }

    private static bool Down(Windows.System.VirtualKey key) =>
        (Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(key) & Windows.UI.Core.CoreVirtualKeyStates.Down) != 0;
}
