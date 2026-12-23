using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using Windows.System;
using Windows.UI.Core;

namespace TablePro.App.Views;

// The find bar over a results grid, laid out as the SQL editor's: a box, the count, Previous, Next and Close.
internal sealed partial class GridFindBar : UserControl
{
    private readonly TextBox _box;
    private readonly TextBlock _count = new()
    {
        VerticalAlignment = VerticalAlignment.Center,
        MinWidth = 64,
        Margin = new Thickness(8, 0, 4, 0),
    };

    public GridFindBar()
    {
        HorizontalAlignment = HorizontalAlignment.Right;
        VerticalAlignment = VerticalAlignment.Top;
        Margin = new Thickness(8, 8, 8, 4);
        Visibility = Visibility.Collapsed;
        var placeholder = Strings.Get("FindBarFind");
        _box = new TextBox { PlaceholderText = placeholder };
        AutomationProperties.SetName(_box, placeholder);
        AutomationProperties.SetAutomationId(_box, "GridFindBox");
        AutomationProperties.SetAutomationId(_count, "GridFindCount");
        AutomationProperties.SetLiveSetting(_count, AutomationLiveSetting.Polite);

        // The box gives way first where the grid is narrower than the bar.
        var row = new FieldGrid { ColumnSpacing = 4, MaxWidth = 430 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.Children.Add(_box);
        row.Children.Add(_count);
        row.Children.Add(Button("", "FindBarPrevious", "GridFindPrevious", () => NextRequested?.Invoke(this, true)));
        row.Children.Add(Button("", "FindBarNext", "GridFindNext", () => NextRequested?.Invoke(this, false)));
        row.Children.Add(Button("", "FindBarClose", "GridFindClose", () => CloseRequested?.Invoke(this, EventArgs.Empty)));
        for (var column = 1; column < row.Children.Count; column++)
        {
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Grid.SetColumn((FrameworkElement)row.Children[column], column);
        }

        Content = row;

        _box.TextChanged += (_, _) => QueryChanged?.Invoke(this, EventArgs.Empty);
        _box.KeyDown += OnBoxKeyDown;
        KeyDown += OnBarKeyDown;
    }

    public event EventHandler? QueryChanged;

    // True to go back.
    public event EventHandler<bool>? NextRequested;

    public event EventHandler? CloseRequested;

    public bool IsOpen => Visibility == Visibility.Visible;

    public string Query => _box.Text;

    public void Open()
    {
        Visibility = Visibility.Visible;
        _box.Focus(FocusState.Keyboard);
        _box.SelectAll();
    }

    public void Close() => Visibility = Visibility.Collapsed;

    public void Show(GridSearchStatus status)
    {
        var text = !status.Answered || _box.Text.Length == 0
            ? string.Empty
            : status.Count == 0
                ? Strings.Get("FindBarNoResults")
                : Strings.Format(
                    "FindBarPosition",
                    status.Position,
                    status.AtLeast
                        ? Strings.Format("FindBarAtLeast", status.Count)
                        : status.Count.ToString("N0", System.Globalization.CultureInfo.CurrentCulture));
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

    // Enter and F3 go to the next match, with Shift the previous one, as in the SQL editor's bar.
    private void OnBoxKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is VirtualKey.Enter or VirtualKey.F3)
        {
            NextRequested?.Invoke(this, Down(VirtualKey.Shift));
            e.Handled = true;
        }
    }

    // Escape from the box or any button of the bar.
    private void OnBarKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Escape)
        {
            CloseRequested?.Invoke(this, EventArgs.Empty);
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
