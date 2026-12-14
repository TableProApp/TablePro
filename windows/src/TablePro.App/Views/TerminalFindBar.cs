using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Services;
using TablePro.Interop;
using TablePro.Terminal;
using Windows.System;
using Windows.UI.Core;

namespace TablePro.App.Views;

// Find in the terminal's scrollback, laid out as the grid's find bar. The core searches the whole history; Enter steps
// up into older output, as a search from the prompt does, and Shift+Enter back down.
internal sealed partial class TerminalFindBar : UserControl
{
    private readonly TerminalControl _terminal;
    private readonly TextBox _box;
    private readonly TextBlock _count = new()
    {
        VerticalAlignment = VerticalAlignment.Center,
        MinWidth = 64,
        Margin = new Thickness(8, 0, 4, 0),
    };

    private int _searches;

    public TerminalFindBar(TerminalControl terminal)
    {
        _terminal = terminal;
        HorizontalAlignment = HorizontalAlignment.Right;
        Margin = new Thickness(8, 4, 8, 4);
        Visibility = Visibility.Collapsed;
        var placeholder = Strings.Get("FindBarFind");
        _box = new TextBox { PlaceholderText = placeholder, Width = 240 };
        AutomationProperties.SetName(_box, placeholder);
        AutomationProperties.SetAutomationId(_box, "TerminalFindBox");
        AutomationProperties.SetAutomationId(_count, "TerminalFindCount");
        AutomationProperties.SetLiveSetting(_count, AutomationLiveSetting.Polite);

        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
        row.Children.Add(_box);
        row.Children.Add(_count);
        row.Children.Add(Button("", "TerminalFindOlder", "TerminalFindOlder", () => Step(older: true)));
        row.Children.Add(Button("", "TerminalFindNewer", "TerminalFindNewer", () => Step(older: false)));
        row.Children.Add(Button("", "FindBarClose", "TerminalFindClose", Close));
        Content = row;

        _box.TextChanged += async (_, _) => await SearchAsync().ConfigureAwait(true);
        _box.KeyDown += OnBoxKeyDown;
        KeyDown += OnBarKeyDown;
    }

    public bool IsOpen => Visibility == Visibility.Visible;

    public void Open()
    {
        Visibility = Visibility.Visible;
        _box.Focus(FocusState.Keyboard);
        _box.SelectAll();
    }

    // The matches go with the bar, and the keyboard goes back to the terminal.
    public void Close()
    {
        Visibility = Visibility.Collapsed;
        _searches++;
        _terminal.Session?.ClearSearch();
        Show(string.Empty);
        _terminal.Invalidate();
        _terminal.FocusTerminal();
    }

    // A later search, or a close, outdates the answer to an earlier one.
    private async Task SearchAsync()
    {
        var search = ++_searches;
        var needle = _box.Text;
        if (_terminal.Session is not { } session)
        {
            return;
        }

        if (needle.Length == 0)
        {
            session.ClearSearch();
            Show(string.Empty);
            _terminal.Invalidate();
            return;
        }

        try
        {
            var state = await session.SearchAsync(needle).ConfigureAwait(true);
            if (search != _searches)
            {
                return;
            }

            ShowState(state.Total, state.Selected);
            _terminal.Invalidate();
        }
        catch (TableProException)
        {
            // The program ended under the search; its last screen is no longer searched.
        }
    }

    private void Step(bool older)
    {
        if (_terminal.Session is not { } session || _box.Text.Length == 0)
        {
            return;
        }

        try
        {
            if (session.SearchStep(older) is { } found)
            {
                ShowState(found.Total, found.Index);
            }
        }
        catch (TableProException)
        {
            // As in a search: the session ended.
        }

        _terminal.Invalidate();
    }

    private void ShowState(long total, long? selected) => Show(total == 0
        ? Strings.Get("FindBarNoResults")
        : selected is { } index
            ? Strings.Format("FindBarPosition", index + 1, total.ToString("N0", System.Globalization.CultureInfo.CurrentCulture))
            : total.ToString("N0", System.Globalization.CultureInfo.CurrentCulture));

    private void Show(string text)
    {
        if (string.Equals(_count.Text, text, StringComparison.Ordinal))
        {
            return;
        }

        _count.Text = text;
        // A TextBlock that changes text is not read out by itself, so its live region is raised.
        if (AutomationPeer.ListenerExists(AutomationEvents.LiveRegionChanged))
        {
            FrameworkElementAutomationPeer.CreatePeerForElement(_count)
                .RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
        }
    }

    private void OnBoxKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is VirtualKey.Enter or VirtualKey.F3)
        {
            Step(older: !Down(VirtualKey.Shift));
            e.Handled = true;
        }
    }

    private void OnBarKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Escape)
        {
            Close();
            e.Handled = true;
        }
    }

    private static bool Down(VirtualKey key) =>
        InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(CoreVirtualKeyStates.Down);

    private static Button Button(string glyph, string tipName, string automationId, Action action)
    {
        var button = new Button
        {
            Content = new FontIcon { Glyph = glyph, FontSize = 12 },
            Padding = new Thickness(8, 6, 8, 6),
        };
        var tip = Strings.Get(tipName);
        ToolTipService.SetToolTip(button, tip);
        AutomationProperties.SetName(button, tip);
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += (_, _) => action();
        return button;
    }
}
