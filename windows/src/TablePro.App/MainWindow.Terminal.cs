using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Terminal.Model;

namespace TablePro.App;

// Terminal tabs' commands, shown only while Settings has the terminal on (docs/decisions/0048-terminal-tabs.md).
public sealed partial class MainWindow
{
    private void ShowTerminalCommands(WorkspaceView? workspace)
    {
        var enabled = _workbench.Settings.TerminalEnabled;
        MenuNewTerminalTab.Visibility = enabled ? Visibility.Visible : Visibility.Collapsed;
        MenuNewTerminalTab.IsEnabled = workspace is { CanOpenTerminal: true };
        var offer = enabled ? workspace?.TerminalOffer : null;
        MenuOpenClient.Visibility = offer is null ? Visibility.Collapsed : Visibility.Visible;
        if (offer is not null)
        {
            MenuOpenClient.Text = Strings.Format("MenuOpenClient", TerminalLaunch.ClientName(offer));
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

    // WinUI takes no accelerator on the backquote key, so Ctrl with its scan code opens a terminal on every layout, even
    // from a control that handled the key.
    private void OnRootKeyDown(object sender, KeyRoutedEventArgs e)
    {
        // Ctrl alone, as the keymap reserves it; the shifted chord stays free for other commands.
        var exact = Down(Windows.System.VirtualKey.Control) && !Down(Windows.System.VirtualKey.Menu)
            && !Down(Windows.System.VirtualKey.Shift) && !Down(Windows.System.VirtualKey.LeftWindows)
            && !Down(Windows.System.VirtualKey.RightWindows);
        if (exact && e.KeyStatus.ScanCode == AppKeys.BackquoteScanCode && !e.KeyStatus.WasKeyDown
            && Workspace is { CanOpenTerminal: true } workspace)
        {
            workspace.NewTerminalTab();
            e.Handled = true;
        }
    }

    private static bool Down(Windows.System.VirtualKey key) =>
        (Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(key) & Windows.UI.Core.CoreVirtualKeyStates.Down) != 0;
}
