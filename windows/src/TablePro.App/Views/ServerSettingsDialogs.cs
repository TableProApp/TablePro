using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Each list reads on an editor session of its own; a failed refresh keeps the rows it already showed.
internal static class ServerSettingsDialogs
{
    private const double DialogWidth = 960;
    private const double ListHeight = 320;
    private const double NameWidth = 220;
    private const double ValueWidth = 260;
    private const double CategoryWidth = 170;

    public static async Task ShowAsync(
        FrameworkElement owner,
        DatabaseSession session,
        ServerSettingsSupportInfo support)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(support);
        if ((!support.Variables && !support.Status) || owner.XamlRoot is null
            || WindowDialogs.IsOpen(owner.XamlRoot))
        {
            return;
        }

        await new ServerSettingsDialog(owner, session, support).ShowAsync().ConfigureAwait(true);
    }

    private static Brush SecondaryBrush => (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"];

    private static Grid Columns()
    {
        var grid = new Grid { ColumnSpacing = 8 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(NameWidth) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(ValueWidth) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(CategoryWidth) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        return grid;
    }

    private static Grid Header()
    {
        var grid = Columns();
        grid.Margin = new Thickness(12, 0, 12, 0);
        Put(grid, 0, "ServerSettingsColumnName", caption: true);
        Put(grid, 1, "ServerSettingsColumnValue", caption: true);
        Put(grid, 2, "ServerSettingsColumnCategory", caption: true);
        Put(grid, 3, "ServerSettingsColumnDescription", caption: true);
        return grid;
    }

    private static TextBlock Put(Grid grid, int column, string key, bool caption = false) =>
        PutText(grid, column, Strings.Get(key), caption);

    private static TextBlock PutText(Grid grid, int column, string text, bool caption = false)
    {
        var block = new TextBlock
        {
            Text = text,
            TextTrimming = TextTrimming.CharacterEllipsis,
            TextWrapping = TextWrapping.NoWrap,
            VerticalAlignment = VerticalAlignment.Center,
        };
        if (caption)
        {
            block.Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"];
            block.Foreground = SecondaryBrush;
        }

        Grid.SetColumn(block, column);
        grid.Children.Add(block);
        return block;
    }

    // One row's wording and filter text; the value carries its unit as the dialog shows it.
    private sealed record SettingRow(
        string Name,
        string? Value,
        string? Category,
        string? Description,
        string? Unit)
    {
        public string ValueText
        {
            get
            {
                if (string.IsNullOrEmpty(Unit))
                {
                    return Value ?? string.Empty;
                }

                return string.IsNullOrEmpty(Value)
                    ? Unit
                    : Strings.Format("ServerSettingsValueWithUnit", Value, Unit);
            }
        }

        public string AccessibleName
        {
            get
            {
                List<string> parts = [];
                foreach (var part in new[] { Name, ValueText, Category, Description })
                {
                    if (!string.IsNullOrEmpty(part))
                    {
                        parts.Add(part);
                    }
                }

                return Strings.List(parts);
            }
        }

        public bool Matches(string filter) =>
            Name.Contains(filter, StringComparison.CurrentCultureIgnoreCase)
            || ValueText.Contains(filter, StringComparison.CurrentCultureIgnoreCase)
            || Category?.Contains(filter, StringComparison.CurrentCultureIgnoreCase) == true
            || Description?.Contains(filter, StringComparison.CurrentCultureIgnoreCase) == true;
    }

    // A ListView virtualizes its rows, so a server with thousands of variables or counters builds only what shows.
    private sealed class SettingList
    {
        private readonly DatabaseSession _session;
        private readonly bool _variables;
        private readonly ListView _list;
        private readonly TextBlock _empty;
        private readonly Button _refresh;
        private IReadOnlyList<SettingRow> _rows = [];
        private string _filter = string.Empty;
        private bool _loaded;

        public SettingList(DatabaseSession session, bool variables)
        {
            _session = session;
            _variables = variables;
            _list = new ListView
            {
                SelectionMode = ListViewSelectionMode.None,
                IsItemClickEnabled = false,
                HorizontalAlignment = HorizontalAlignment.Stretch,
                VerticalAlignment = VerticalAlignment.Stretch,
            };
            var itemStyle = new Style(typeof(ListViewItem));
            itemStyle.Setters.Add(
                new Setter(Control.HorizontalContentAlignmentProperty, HorizontalAlignment.Stretch));
            itemStyle.Setters.Add(new Setter(Control.PaddingProperty, new Thickness(12, 6, 12, 6)));
            _list.ItemContainerStyle = itemStyle;
            _list.ContainerContentChanging += OnContainerContentChanging;
            AutomationProperties.SetAutomationId(
                _list, variables ? "ServerSettingsVariablesList" : "ServerSettingsStatusList");
            AutomationProperties.SetName(
                _list, Strings.Get(variables ? "ServerSettingsVariables" : "ServerSettingsStatus"));

            _empty = new TextBlock
            {
                TextAlignment = TextAlignment.Center,
                TextWrapping = TextWrapping.Wrap,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(24),
                Foreground = SecondaryBrush,
                Visibility = Visibility.Collapsed,
            };
            AutomationProperties.SetAutomationId(
                _empty, variables ? "ServerSettingsVariablesEmpty" : "ServerSettingsStatusEmpty");
            AutomationProperties.SetLiveSetting(_empty, AutomationLiveSetting.Polite);

            var area = new Grid { Height = ListHeight };
            area.Children.Add(_list);
            area.Children.Add(_empty);

            var filter = new TextBox
            {
                PlaceholderText = Strings.Get("ServerSettingsFilter"),
                MinWidth = 260,
                IsSpellCheckEnabled = false,
            };
            AutomationProperties.SetAutomationId(
                filter, variables ? "ServerSettingsVariablesFilter" : "ServerSettingsStatusFilter");
            AutomationProperties.SetName(filter, Strings.Get("ServerSettingsFilter"));
            filter.TextChanged += (_, _) =>
            {
                _filter = filter.Text.Trim();
                Show();
            };
            _refresh = new Button { Content = Strings.Get("ServerSettingsRefresh") };
            AutomationProperties.SetAutomationId(
                _refresh, variables ? "ServerSettingsVariablesRefresh" : "ServerSettingsStatusRefresh");
            _refresh.Click += (_, _) => RefreshRequested?.Invoke(this, EventArgs.Empty);

            var top = new Grid { ColumnSpacing = 8 };
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.Children.Add(filter);
            Grid.SetColumn(_refresh, 1);
            top.Children.Add(_refresh);

            Section = new StackPanel { Spacing = 4 };
            Section.Children.Add(top);
            Section.Children.Add(Header());
            Section.Children.Add(area);
        }

        public event EventHandler? RefreshRequested;

        public StackPanel Section { get; }

        public void SetBusy(bool busy) => _refresh.IsEnabled = !busy;

        public void Clear()
        {
            _list.ItemsSource = null;
            _rows = [];
        }

        // Null on success; a failed read leaves the rows already shown and says why.
        public async Task<string?> LoadAsync(CancellationToken cancellationToken)
        {
            try
            {
                IReadOnlyList<ServerSettingInfo> settings = _variables
                    ? await _session.ServerVariablesAsync(cancellationToken).ConfigureAwait(true)
                    : await _session.ServerStatusAsync(cancellationToken).ConfigureAwait(true);
                _rows = [.. settings.Select(setting => new SettingRow(
                    setting.Name,
                    setting.Value,
                    setting.Category,
                    setting.Description,
                    setting.Unit))];
                _loaded = true;
                Show();
                return null;
            }
            catch (TableProException exception)
            {
                return Strings.Error(exception.Error);
            }
        }

        private void Show()
        {
            var shown = string.IsNullOrEmpty(_filter)
                ? _rows
                : [.. _rows.Where(row => row.Matches(_filter))];
            _list.ItemsSource = shown;

            var empty = !_loaded ? null
                : _rows.Count == 0 ? Strings.Get(
                    _variables ? "ServerSettingsNoVariables" : "ServerSettingsNoStatus")
                : shown.Count == 0 ? Strings.Get("ServerSettingsNoMatches")
                : null;
            _empty.Text = empty ?? string.Empty;
            _empty.Visibility = empty is null ? Visibility.Collapsed : Visibility.Visible;
            _list.Visibility = shown.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        }

        private void OnContainerContentChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
        {
            if (args.InRecycleQueue)
            {
                args.ItemContainer.Content = null;
                return;
            }

            if (args.Item is not SettingRow row)
            {
                return;
            }

            var grid = Columns();
            var name = PutText(grid, 0, row.Name);
            var value = PutText(grid, 1, row.ValueText);
            var category = PutText(grid, 2, row.Category ?? string.Empty);
            var description = PutText(grid, 3, row.Description ?? string.Empty);
            if (!string.IsNullOrEmpty(row.Name))
            {
                ToolTipService.SetToolTip(name, row.Name);
            }

            if (!string.IsNullOrEmpty(row.ValueText))
            {
                ToolTipService.SetToolTip(value, row.ValueText);
            }

            if (!string.IsNullOrEmpty(row.Category))
            {
                ToolTipService.SetToolTip(category, row.Category);
            }

            if (!string.IsNullOrEmpty(row.Description))
            {
                ToolTipService.SetToolTip(description, row.Description);
            }

            args.ItemContainer.Content = grid;
            args.ItemContainer.Tag = row;
            AutomationProperties.SetName(args.ItemContainer, row.AccessibleName);
        }
    }

    private sealed class ServerSettingsDialog : IDisposable
    {
        private readonly FrameworkElement _owner;
        private readonly CancellationTokenSource _lifetime = new();
        private readonly SelectorBar _sections = new();
        private readonly SelectorBarItem _variablesItem;
        private readonly SelectorBarItem _statusItem;
        private readonly SettingList? _variables;
        private readonly SettingList? _status;
        private readonly InfoBar _notice = new()
        {
            IsClosable = false,
            IsOpen = false,
            Severity = InfoBarSeverity.Error,
        };

        private readonly ProgressRing _busy = new()
        {
            Width = 20,
            Height = 20,
            IsActive = false,
            Visibility = Visibility.Collapsed,
            VerticalAlignment = VerticalAlignment.Center,
        };

        private readonly ContentDialog _dialog;
        private int _generation;
        private readonly bool _switching;
        private bool _closed;

        public ServerSettingsDialog(
            FrameworkElement owner,
            DatabaseSession session,
            ServerSettingsSupportInfo support)
        {
            _owner = owner;
            _variables = support.Variables ? new SettingList(session, variables: true) : null;
            _status = support.Status ? new SettingList(session, variables: false) : null;

            _variablesItem = new SelectorBarItem
            {
                Text = Strings.Get("ServerSettingsVariables"),
                Visibility = support.Variables ? Visibility.Visible : Visibility.Collapsed,
            };
            AutomationProperties.SetAutomationId(_variablesItem, "ServerVariablesItem");
            _statusItem = new SelectorBarItem
            {
                Text = Strings.Get("ServerSettingsStatus"),
                Visibility = support.Status ? Visibility.Visible : Visibility.Collapsed,
            };
            AutomationProperties.SetAutomationId(_statusItem, "ServerStatusItem");
            _sections.Items.Add(_variablesItem);
            _sections.Items.Add(_statusItem);
            AutomationProperties.SetAutomationId(_sections, "ServerSettingsTabs");
            AutomationProperties.SetName(_sections, Strings.Get("ServerSettingsTitle"));
            _sections.SelectionChanged += OnSectionChanged;

            if (_variables is not null)
            {
                _variables.RefreshRequested += async (_, _) => await LoadAsync().ConfigureAwait(true);
            }

            if (_status is not null)
            {
                _status.RefreshRequested += async (_, _) => await LoadAsync().ConfigureAwait(true);
            }

            AutomationProperties.SetAutomationId(_busy, "ServerSettingsProgress");
            AutomationProperties.SetName(_busy, Strings.Get("ServerSettingsLoading"));
            AutomationProperties.SetAutomationId(_notice, "ServerSettingsError");

            var top = new Grid { ColumnSpacing = 8 };
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.Children.Add(_sections);
            Grid.SetColumn(_busy, 1);
            top.Children.Add(_busy);

            var host = new Grid();
            if (_variables is not null)
            {
                host.Children.Add(_variables.Section);
            }

            if (_status is not null)
            {
                host.Children.Add(_status.Section);
            }

            var content = new StackPanel { Spacing = 12, Width = DialogWidth };
            content.Children.Add(top);
            content.Children.Add(_notice);
            content.Children.Add(host);

            _dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Get("ServerSettingsTitle"),
                Content = content,
                CloseButtonText = Strings.Get("Close"),
                DefaultButton = ContentDialogButton.Close,
            };
            _dialog.Resources["ContentDialogMaxWidth"] = DialogWidth + 48;
            AutomationProperties.SetAutomationId(_dialog, "ServerSettingsDialog");

            // The bar's own first selection comes back through the handler while the dialog is still being built.
            _switching = true;
            _sections.SelectedItem = support.Variables ? _variablesItem : _statusItem;
            _switching = false;
            ShowSection(_sections.SelectedItem);
        }

        public async Task ShowAsync()
        {
            try
            {
                var showing = WindowDialogs.ShowAsync(_dialog, _owner);
                _ = LoadAsync();
                await showing.ConfigureAwait(true);
            }
            finally
            {
                _closed = true;
                _lifetime.Cancel();
                _variables?.Clear();
                _status?.Clear();
                Dispose();
            }
        }

        public void Dispose() => _lifetime.Dispose();

        private async Task LoadAsync()
        {
            var generation = ++_generation;
            SetBusy(true);
            _notice.IsOpen = false;
            try
            {
                List<Task<string?>> loads = [];
                if (_variables is not null)
                {
                    loads.Add(_variables.LoadAsync(_lifetime.Token));
                }

                if (_status is not null)
                {
                    loads.Add(_status.LoadAsync(_lifetime.Token));
                }

                var errors = await Task.WhenAll(loads).ConfigureAwait(true);
                if (_closed || generation != _generation)
                {
                    return;
                }

                var message = Strings.Sentences([.. errors.OfType<string>().Distinct()]);
                if (message.Length > 0)
                {
                    ShowNotice(message);
                }
            }
            catch (OperationCanceledException)
            {
                // The dialog closed while the lists were still on their way.
            }
            catch (ObjectDisposedException)
            {
                if (!_closed)
                {
                    _dialog.Hide();
                }
            }
            finally
            {
                if (!_closed && generation == _generation)
                {
                    SetBusy(false);
                }
            }
        }

        private void SetBusy(bool busy)
        {
            _busy.IsActive = busy;
            _busy.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
            _variables?.SetBusy(busy);
            _status?.SetBusy(busy);
        }

        private void ShowNotice(string message)
        {
            _notice.Message = message;
            // Narrator reads an InfoBar when it opens, not when its text changes.
            _notice.IsOpen = false;
            _notice.IsOpen = true;
        }

        private void OnSectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
        {
            if (!_switching)
            {
                ShowSection(sender.SelectedItem);
            }
        }

        private void ShowSection(SelectorBarItem? selected)
        {
            if (_variables is not null)
            {
                _variables.Section.Visibility = ReferenceEquals(selected, _variablesItem)
                    ? Visibility.Visible
                    : Visibility.Collapsed;
            }

            if (_status is not null)
            {
                _status.Section.Visibility = ReferenceEquals(selected, _statusItem)
                    ? Visibility.Visible
                    : Visibility.Collapsed;
            }
        }
    }
}