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

    private string? _wanted;
    private bool _changed;
    private bool _searching;
    private bool? _step;
    private bool _boxIsTarget;

    public TerminalFindBar(TerminalControl terminal)
    {
        _terminal = terminal;
        HorizontalAlignment = HorizontalAlignment.Right;
        Margin = new Thickness(8, 4, 8, 4);
        Visibility = Visibility.Collapsed;
        var placeholder = Strings.Get("FindBarFind");
        _box = new TextBox { PlaceholderText = placeholder };
        AutomationProperties.SetName(_box, placeholder);
        AutomationProperties.SetAutomationId(_box, "TerminalFindBox");
        AutomationProperties.SetAutomationId(_count, "TerminalFindCount");
        AutomationProperties.SetLiveSetting(_count, AutomationLiveSetting.Polite);

        // The box gives way first where the terminal is narrower than the bar.
        var row = new FieldGrid { ColumnSpacing = 4, MaxWidth = 430 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.Children.Add(_box);
        row.Children.Add(_count);
        row.Children.Add(Button("", "TerminalFindOlder", "TerminalFindOlder", () => Step(older: true)));
        row.Children.Add(Button("", "TerminalFindNewer", "TerminalFindNewer", () => Step(older: false)));
        row.Children.Add(Button("", "FindBarClose", "TerminalFindClose", Close));
        for (var column = 1; column < row.Children.Count; column++)
        {
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Grid.SetColumn((FrameworkElement)row.Children[column], column);
        }

        Content = row;

        _box.TextChanged += async (_, _) => await SearchAsync(_box.Text).ConfigureAwait(true);
        _box.KeyDown += OnBoxKeyDown;
        _box.GotFocus += (_, _) => _boxIsTarget = true;
        terminal.GotFocus += (_, _) => _boxIsTarget = false;
        KeyDown += OnBarKeyDown;
    }

    public bool IsOpen => Visibility == Visibility.Visible;

    // The search box when it had the keyboard last, which Edit's Copy, Paste and Select All then reach instead of the
    // program; opening the menu takes the keyboard, so the box's own focus cannot say it.
    public TextBox? FocusedBox => IsOpen && _boxIsTarget ? _box : null;

    // The text kept from the last time searches again, since the core let go of its matches at the close.
    public void Open()
    {
        Visibility = Visibility.Visible;
        _box.Focus(FocusState.Keyboard);
        _box.SelectAll();
        if (_box.Text.Length > 0)
        {
            _ = SearchAsync(_box.Text);
        }
    }

    // The matches go with the bar, and the keyboard goes back to the terminal.
    public void Close()
    {
        Visibility = Visibility.Collapsed;
        _boxIsTarget = false;
        _ = SearchAsync(string.Empty);
        _terminal.FocusTerminal();
    }

    // One search at a time, the latest asked for applied last: the core holds one search, and each call replaces it.
    private async Task SearchAsync(string needle)
    {
        // A step asked for belongs to the search before it, which this one replaces.
        _step = null;
        _wanted = needle;
        _changed = true;
        if (_searching)
        {
            return;
        }

        _searching = true;
        try
        {
            while (_changed && _terminal.Session is { } session)
            {
                var next = _wanted ?? string.Empty;
                _changed = false;
                if (next.Length == 0)
                {
                    session.ClearSearch();
                    Show(string.Empty);
                }
                else
                {
                    var state = await session.SearchAsync(next).ConfigureAwait(true);
                    // A Reopen in the meantime gave the terminal another session, whose search this is not.
                    if (!_changed && ReferenceEquals(session, _terminal.Session))
                    {
                        ShowState(state.Total, state.Selected);
                    }
                }

                // A step asked for while the search ran moves through that search's matches once it is the latest.
                if (!_changed && _step is { } older && ReferenceEquals(session, _terminal.Session))
                {
                    _step = null;
                    StepNow(session, older);
                }

                _terminal.Invalidate();
            }

            _step = null;
        }
        catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
        {
            // The program ended, or its tab closed, under the search.
        }
        finally
        {
            _searching = false;
        }
    }

    // A new program, once attached, searches for what the open bar still shows.
    public void Restart()
    {
        if (IsOpen && _box.Text.Length > 0)
        {
            _ = SearchAsync(_box.Text);
        }
    }

    // A new program has no search: the count goes, and the next Open searches again.
    public void Reset()
    {
        _wanted = null;
        _changed = false;
        _step = null;
        Show(string.Empty);
    }

    // Behind a search still running, so Enter right after typing moves through the matches of what was typed.
    private void Step(bool older)
    {
        if (_terminal.Session is not { } session || _box.Text.Length == 0)
        {
            return;
        }

        if (_searching)
        {
            _step = older;
            return;
        }

        StepNow(session, older);
        _terminal.Invalidate();
    }

    private void StepNow(TerminalSession session, bool older)
    {
        try
        {
            // No match left, as after a clear, says so rather than keeping the last count.
            if (session.SearchStep(older) is { } found)
            {
                ShowState(found.Total, found.Index);
            }
            else
            {
                ShowState(0, null);
            }
        }
        catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
        {
            // As in a search: the session ended.
        }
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
