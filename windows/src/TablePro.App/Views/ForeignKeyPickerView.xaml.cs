using System.Collections.ObjectModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// The list a foreign key's cell takes its value from; ForeignKeyPicker holds its rules.
public sealed partial class ForeignKeyPickerView : UserControl
{
    private readonly ForeignKeyPicker _picker;
    private readonly string _table;
    private readonly FontFamily _keyFont;
    private readonly Action<CellEdit> _pick;
    private readonly Action _editAsText;
    private readonly ForeignKeyRows _rows = [];
    private IReadOnlyList<ForeignKeyPickerEntry> _shown = [];
    private bool _showing;

    // pick closes the flyout and writes; editAsText closes it and opens the cell's text editor.
    internal ForeignKeyPickerView(
        ForeignKeyPicker picker, string table, EditColumn column, string? keyFont, Action<CellEdit> pick, Action editAsText)
    {
        ArgumentNullException.ThrowIfNull(picker);
        ArgumentNullException.ThrowIfNull(column);
        _picker = picker;
        _table = table;
        _pick = pick;
        _editAsText = editAsText;
        InitializeComponent();

        _keyFont = keyFont is null ? FontFamily : new FontFamily(keyFont);
        TableText.Text = table;
        KeyText.Text = Strings.Format("CellFkKey", picker.Target.Column, picker.Target.RefColumn);
        var search = Strings.Format("CellFkSearch", picker.Target.RefTable.Name);
        Search.PlaceholderText = search;
        AutomationProperties.SetName(Search, search);
        AutomationProperties.SetName(Rows, table);
        Rows.ItemsSource = _rows;
        SetNullButton.Visibility = Visible(column.Nullable);
        SetNullButton.Content = Strings.Get("CellFkSetNull");
        EditAsTextButton.Content = Strings.Get("CellEditAsText");
        RetryButton.Content = Strings.Get("CellFkRetry");
        KeysOnlyButton.Content = Strings.Get("CellFkKeysOnly");
        AutomationProperties.SetName(Reading, Strings.Get("CellFkLoading"));
        ToolTipService.SetToolTip(DisplayButton, Strings.Get("CellFkDisplayTip"));
        _picker.Changed += (_, _) => Show();
        _picker.SelectionChanged += (_, _) => ShowSelection(announce: true);
        Show();
    }

    public void Start()
    {
        Search.Focus(FocusState.Programmatic);
        _ = _picker.Start();
    }

    private void Show()
    {
        var state = _picker.State;
        Reading.IsActive = _picker.IsLoading;
        ShowRows();
        Rows.Visibility = Visible(state == ForeignKeyPickerState.Rows);
        Failure.Visibility = Visible(state == ForeignKeyPickerState.Failed);
        NoRows.Text = state switch
        {
            ForeignKeyPickerState.Loading => Strings.Get("CellFkLoading"),
            ForeignKeyPickerState.NoMatches => Strings.Get("CellFkNoMatches"),
            ForeignKeyPickerState.NotSearchable => Strings.Get("CellFkNotSearchable"),
            ForeignKeyPickerState.AllLeftOut => LeftOut(),
            _ => string.Empty,
        };
        NoRows.Visibility = Visible(NoRows.Text.Length > 0);
        if (state == ForeignKeyPickerState.Failed)
        {
            FailureTitle.Text = Strings.Format("CellFkFailed", _table);
            FailureText.Text = FailureReason();
            FailureText.Visibility = Visible(FailureText.Text.Length > 0);
            KeysOnlyButton.Visibility = Visible(_picker.OffersKeysOnly);
        }

        Note.Text = state == ForeignKeyPickerState.Rows
            ? Lines(
                _picker.HasMore ? Strings.Format("CellFkFirst", _picker.RowCount) : null,
                _picker.LeftOut > 0 ? LeftOut() : null)
            : string.Empty;
        Note.Visibility = Visible(Note.Text.Length > 0);
        DisplayText.Text = Strings.Format(
            "CellFkDisplayed",
            _picker.ShownLabels.Count == 0 ? Strings.Get("CellFkDisplayNone") : Strings.List(_picker.ShownLabels));
        AutomationProperties.SetName(DisplayButton, DisplayText.Text);
        DisplayButton.IsEnabled = _picker.Columns.Count > 0;
        if (!_picker.IsLoading)
        {
            Announce(Outcome());
        }
    }

    private void ShowRows()
    {
        _showing = true;
        if (!ReferenceEquals(_shown, _picker.Entries))
        {
            _shown = _picker.Entries;
            _rows.Clear();
            foreach (var entry in _shown)
            {
                _rows.Add(new ForeignKeyRowView(entry, _keyFont));
            }
        }

        _showing = false;
        ShowSelection(announce: false);
    }

    // The focus stays in the search box while the arrow keys move the selection, so Narrator is told the row.
    private void ShowSelection(bool announce)
    {
        _showing = true;
        Rows.SelectedIndex = _picker.SelectedIndex;
        _showing = false;
        if (_picker.SelectedIndex >= 0)
        {
            var row = _rows[_picker.SelectedIndex];
            Rows.ScrollIntoView(row);
            if (announce)
            {
                Announce(row.ToString());
            }
        }
    }

    private string Outcome() => _picker.State switch
    {
        ForeignKeyPickerState.Rows =>
            Lines(Strings.Plural("CellFkRowsFound", _picker.Entries.Count, _picker.Entries.Count), Note.Text),
        ForeignKeyPickerState.Failed => Lines(FailureTitle.Text, FailureText.Text),
        _ => NoRows.Text,
    };

    // The server's own words say what to change; the app's stand in where there are none.
    private string FailureReason() => _picker.Failure switch
    {
        null => string.Empty,
        { Code: ForeignKeyPicker.MissingKeyColumn } =>
            Strings.Format("CellFkMissingColumn", _table, _picker.Target.RefColumn),
        { } error => error.Server?.Message ?? Strings.Error(error),
    };

    private string LeftOut() => Strings.Plural("CellFkLeftOut", _picker.LeftOut, _picker.LeftOut);

    private void OnSearchChanged(object sender, TextChangedEventArgs e) => _picker.SetSearchText(Search.Text);

    // Before the text box, which keeps Up and Down for its own caret.
    private void OnSearchKeyDown(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.Down:
                _picker.MoveSelection(1);
                e.Handled = true;
                break;
            case VirtualKey.Up:
                _picker.MoveSelection(-1);
                e.Handled = true;
                break;
            case VirtualKey.Enter:
                ChooseSelected();
                e.Handled = true;
                break;
            default:
                break;
        }
    }

    private async void ChooseSelected()
    {
        if (await _picker.ChooseAsync() is { } value)
        {
            _pick(new CellEdit.Text(value));
        }
    }

    private void OnRowClick(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is ForeignKeyRowView row)
        {
            _pick(new CellEdit.Text(row.Entry.Value));
        }
    }

    private void OnRowSelected(object sender, SelectionChangedEventArgs e)
    {
        if (!_showing)
        {
            _picker.Select(Rows.SelectedIndex);
        }
    }

    private void OnRetry(object sender, RoutedEventArgs e) => Read(_picker.RetryAsync());

    private void OnKeysOnly(object sender, RoutedEventArgs e) => Read(_picker.ShowOnlyKeysOnceAsync());

    // The button pressed is gone while the rows are read, so the focus goes back to the search.
    private void Read(Task reading)
    {
        _ = reading;
        Search.Focus(FocusState.Programmatic);
    }

    private void OnDisplayMenuOpening(object? sender, object e)
    {
        DisplayMenu.Items.Clear();
        foreach (var column in _picker.Columns)
        {
            var item = new ToggleMenuFlyoutItem { Text = column.Name, IsChecked = _picker.ShownLabels.Contains(column.Name) };
            item.Click += (_, _) => _ = _picker.ToggleLabelAsync(column.Name);
            DisplayMenu.Items.Add(item);
        }

        var keys = new MenuFlyoutItem { Text = Strings.Get("CellFkKeysOnly") };
        AutomationProperties.SetAutomationId(keys, "CellFkDisplayKeys");
        keys.Click += (_, _) => _ = _picker.ShowOnlyKeysAsync();
        DisplayMenu.Items.Add(new MenuFlyoutSeparator());
        DisplayMenu.Items.Add(keys);
    }

    private void OnSetNull(object sender, RoutedEventArgs e) => _pick(CellEdit.Null.Instance);

    private void OnEditAsText(object sender, RoutedEventArgs e) => _editAsText();

    private void Announce(string message) =>
        (FrameworkElementAutomationPeer.FromElement(Search) ?? FrameworkElementAutomationPeer.CreatePeerForElement(Search))
            ?.RaiseNotificationEvent(
                AutomationNotificationKind.ActionCompleted,
                AutomationNotificationProcessing.MostRecent,
                message,
                "TableProForeignKeyPicker");

    private static string Lines(params string?[] parts) =>
        string.Join(Environment.NewLine, parts.Where(part => !string.IsNullOrEmpty(part)));

    private static Visibility Visible(bool shown) => shown ? Visibility.Visible : Visibility.Collapsed;
}

// Partial, or AOT gives the list no vector to read.
internal sealed partial class ForeignKeyRows : ObservableCollection<ForeignKeyRowView>;

internal sealed partial class ForeignKeyRowView(ForeignKeyPickerEntry entry, FontFamily keyFont)
{
    public ForeignKeyPickerEntry Entry { get; } = entry;

    public FontFamily KeyFont { get; } = keyFont;

    public string Key => Entry is ForeignKeyPickerEntry.Row row ? row.Key : string.Empty;

    public string Label => Entry switch
    {
        ForeignKeyPickerEntry.Typed typed => Strings.Format("CellFkUse", typed.Text),
        ForeignKeyPickerEntry.Row row => row.Label ?? string.Empty,
        _ => string.Empty,
    };

    // A pencil for the typed term, a check mark for the cell's own value.
    public string Glyph => Entry switch
    {
        ForeignKeyPickerEntry.Typed => "\uE70F",
        ForeignKeyPickerEntry.Row { IsCurrent: true } => "\uE73E",
        _ => string.Empty,
    };

    // Narrator reads a list row by this.
    public override string ToString() => Entry switch
    {
        ForeignKeyPickerEntry.Row { IsCurrent: true } => Strings.Format("CellFkCurrentRow", Spoken()),
        ForeignKeyPickerEntry.Row => Spoken(),
        _ => Label,
    };

    private string Spoken() => Label.Length == 0 ? Key : Key + ", " + Label;
}
