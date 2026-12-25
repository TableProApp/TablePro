using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// Each list reads and refreshes on its own, and a failed read is said in that list's section, over the rows it kept.
internal static class ServerSettingsDialogs
{
    private const double MaxContentWidth = 960;
    private const double MinContentWidth = 480;
    private const double MaxListHeight = 320;
    private const double MinListHeight = 120;

    // The dialog's padding and border on both sides, and a gutter to the window's edge.
    private const double FrameWidth = 2 * (24 + 1 + 24);

    private const double SectionSpacing = 4;

    // About three lines; a longer value scrolls.
    private const double ValueHeight = 72;

    // The title, the section bar, a section's filter row, header and notice, the selected value, and the button row,
    // with their padding.
    private const double FrameHeight = 360 + SectionSpacing + ValueHeight;

    // The columns' shares of a row, as they stand at the widest dialog.
    private static readonly double[] ColumnShares = [22, 26, 17, 26];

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

    private static Grid Columns()
    {
        var grid = new Grid { ColumnSpacing = 8 };
        foreach (var share in ColumnShares)
        {
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(share, GridUnitType.Star) });
        }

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
            block.Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"];
        }

        Grid.SetColumn(block, column);
        grid.Children.Add(block);
        return block;
    }

    // Text the core writes comes as a key, worded here as an error code is.
    private static string? Words(ServerSettingText? text, string prefix) => text switch
    {
        ServerSettingText.Server server => server.Text,
        ServerSettingText.App app => Strings.Get(prefix + app.Key.Replace('.', '_')),
        _ => null,
    };

    // One row's wording and filter text; the value carries its unit, and a running total says it is one.
    private sealed record SettingRow(string Name, string ValueText, string? Category, string? Description)
    {
        public static SettingRow Of(ServerSettingInfo setting)
        {
            var value = setting.Value ?? string.Empty;
            if (value.Length > 0 && !string.IsNullOrEmpty(setting.Unit))
            {
                value = Strings.Format("ServerSettingsValueWithUnit", value, setting.Unit);
            }

            if (value.Length > 0 && setting.Measure == ServerSettingMeasure.Total)
            {
                value = Strings.Format("ServerSettingsValueTotal", value);
            }

            return new SettingRow(
                setting.Name,
                value,
                Words(setting.Category, "ServerSettingCategory_"),
                Words(setting.Description, "ServerSettingDescription_"));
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
        private readonly CancellationToken _lifetime;
        private readonly ListView _list;
        private readonly TextBox _value;
        private readonly TextBlock _empty;
        private readonly Grid _area;
        private readonly Button _refresh;
        private readonly InfoBar _failure;
        private readonly ProgressRing _busy = new()
        {
            Width = 20,
            Height = 20,
            IsActive = false,
            Visibility = Visibility.Collapsed,
            VerticalAlignment = VerticalAlignment.Center,
        };

        private IReadOnlyList<SettingRow> _rows = [];
        private string _filter = string.Empty;
        private DateTime? _readAt;

        public SettingList(DatabaseSession session, bool variables, CancellationToken lifetime)
        {
            _session = session;
            _variables = variables;
            _lifetime = lifetime;
            _list = new ListView
            {
                SelectionMode = ListViewSelectionMode.Single,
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
            _list.ContextRequested += OnContextRequested;
            // Scoped to the list, so Ctrl+C in the filter and in the value copies what is selected there.
            var copy = new KeyboardAccelerator
            {
                Key = VirtualKey.C,
                Modifiers = VirtualKeyModifiers.Control,
                ScopeOwner = _list,
            };
            copy.Invoked += (_, args) =>
            {
                args.Handled = true;
                CopyValue();
            };
            _list.KeyboardAccelerators.Add(copy);
            _list.KeyboardAcceleratorPlacementMode = KeyboardAcceleratorPlacementMode.Hidden;
            AutomationProperties.SetAutomationId(_list, AutomationId("List"));
            AutomationProperties.SetName(
                _list, Strings.Get(variables ? "ServerSettingsVariables" : "ServerSettingsStatus"));

            // Multi-line before the text: a single-line TextBox keeps only a value's first line.
            _value = new TextBox
            {
                AcceptsReturn = true,
                Height = ValueHeight,
                IsReadOnly = true,
                IsSpellCheckEnabled = false,
                TextWrapping = TextWrapping.Wrap,
            };
            ScrollViewer.SetVerticalScrollBarVisibility(_value, ScrollBarVisibility.Auto);
            AutomationProperties.SetAutomationId(_value, AutomationId("Value"));
            _list.SelectionChanged += (_, _) => ShowValue();
            ShowValue();

            _empty = new TextBlock
            {
                TextAlignment = TextAlignment.Center,
                TextWrapping = TextWrapping.Wrap,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(24),
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
                Visibility = Visibility.Collapsed,
            };
            AutomationProperties.SetAutomationId(_empty, AutomationId("Empty"));
            AutomationProperties.SetLiveSetting(_empty, AutomationLiveSetting.Polite);

            _area = new Grid { Height = MaxListHeight };
            _area.Children.Add(_list);
            _area.Children.Add(_empty);

            var filter = new TextBox
            {
                PlaceholderText = Strings.Get("ServerSettingsFilter"),
                IsSpellCheckEnabled = false,
            };
            AutomationProperties.SetAutomationId(filter, AutomationId("Filter"));
            AutomationProperties.SetName(filter, Strings.Get("ServerSettingsFilter"));
            filter.TextChanged += (_, _) =>
            {
                _filter = filter.Text.Trim();
                Show();
            };
            _refresh = new Button { Content = Strings.Get("ServerSettingsRefresh") };
            AutomationProperties.SetAutomationId(_refresh, AutomationId("Refresh"));
            _refresh.Click += (_, _) => RefreshRequested?.Invoke(this, EventArgs.Empty);

            AutomationProperties.SetAutomationId(_busy, AutomationId("Progress"));
            AutomationProperties.SetName(_busy, Strings.Get("ServerSettingsLoading"));

            _failure = new InfoBar
            {
                Title = Strings.Get(variables ? "ServerSettingsVariablesFailed" : "ServerSettingsStatusFailed"),
                IsClosable = false,
                IsOpen = false,
                Severity = InfoBarSeverity.Error,
            };
            AutomationProperties.SetAutomationId(_failure, AutomationId("Error"));

            var top = new Grid { ColumnSpacing = 8 };
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.Children.Add(filter);
            Grid.SetColumn(_busy, 1);
            top.Children.Add(_busy);
            Grid.SetColumn(_refresh, 2);
            top.Children.Add(_refresh);

            Section = new StackPanel { Spacing = SectionSpacing };
            Section.Children.Add(top);
            Section.Children.Add(_failure);
            Section.Children.Add(Header());
            Section.Children.Add(_area);
            Section.Children.Add(_value);
        }

        public event EventHandler? RefreshRequested;

        public StackPanel Section { get; }

        private SettingRow? Selected => _list.SelectedItem as SettingRow;

        public void FitList(double height) => _area.Height = height;

        public void Clear()
        {
            _list.ItemsSource = null;
            _rows = [];
        }

        // A failed read keeps the rows already shown and says, over them, when they were read.
        public async Task LoadAsync()
        {
            SetBusy(true);
            try
            {
                IReadOnlyList<ServerSettingInfo> settings = _variables
                    ? await _session.ServerVariablesAsync(_lifetime).ConfigureAwait(true)
                    : await _session.ServerStatusAsync(_lifetime).ConfigureAwait(true);
                _rows = [.. settings.Select(SettingRow.Of)];
                _readAt = DateTime.Now;
                _failure.IsOpen = false;
                Show();
            }
            catch (TableProException exception)
            {
                ShowFailure(Strings.Error(exception.Error));
            }
            finally
            {
                SetBusy(false);
            }
        }

        private string AutomationId(string part) =>
            (_variables ? "ServerSettingsVariables" : "ServerSettingsStatus") + part;

        private void SetBusy(bool busy)
        {
            _refresh.IsEnabled = !busy;
            _busy.IsActive = busy;
            _busy.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        }

        private void ShowFailure(string error)
        {
            _failure.Message = _readAt is { } readAt
                ? Strings.Sentences(error, Strings.Format("ServerSettingsStale", readAt))
                : error;
            // Narrator reads an InfoBar when it opens, not when its text changes.
            _failure.IsOpen = false;
            _failure.IsOpen = true;
        }

        // The same setting stays selected through a filter or a refresh that still lists it.
        private void Show()
        {
            var selected = Selected?.Name;
            var shown = string.IsNullOrEmpty(_filter)
                ? _rows
                : [.. _rows.Where(row => row.Matches(_filter))];
            _list.ItemsSource = shown;
            if (selected is not null)
            {
                _list.SelectedItem = shown.FirstOrDefault(row => string.Equals(row.Name, selected, StringComparison.Ordinal));
            }

            var empty = _readAt is null ? null
                : _rows.Count == 0 ? Strings.Get(_variables ? "ServerSettingsNoVariables" : "ServerSettingsNoStatus")
                : shown.Count == 0 ? Strings.Get("ServerSettingsNoMatches")
                : null;
            _empty.Text = empty ?? string.Empty;
            _empty.Visibility = empty is null ? Visibility.Collapsed : Visibility.Visible;
            _list.Visibility = shown.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        }

        private void ShowValue()
        {
            var row = Selected;
            _value.Text = row?.ValueText ?? string.Empty;
            // Only without a selection, since a selected setting can have an empty value.
            _value.PlaceholderText = row is null ? Strings.Get("ServerSettingsValueHint") : string.Empty;
            AutomationProperties.SetName(
                _value,
                row is null
                    ? Strings.Get("ServerSettingsColumnValue")
                    : Strings.Format("JoinLabelValue", Strings.Get("ServerSettingsColumnValue"), row.Name));
        }

        private void CopyValue()
        {
            if (Selected is { ValueText.Length: > 0 } row)
            {
                AppClipboard.Copy(row.ValueText, _list);
            }
        }

        // The row under the pointer, or the focused one from the keyboard, is the one the menu copies.
        private void OnContextRequested(UIElement sender, ContextRequestedEventArgs args)
        {
            var element = args.OriginalSource as DependencyObject;
            while (element is not null and not ListViewItem)
            {
                element = VisualTreeHelper.GetParent(element);
            }

            if (element is not ListViewItem container || _list.ItemFromContainer(container) is not SettingRow row)
            {
                return;
            }

            args.Handled = true;
            _list.SelectedItem = row;
            var copy = new MenuFlyoutItem
            {
                Text = Strings.Get("ServerSettingsCopyValue"),
                Icon = new SymbolIcon(Symbol.Copy),
                IsEnabled = row.ValueText.Length > 0,
                KeyboardAcceleratorTextOverride = Strings.Get("ServerSettingsCopyValueKeys"),
            };
            AutomationProperties.SetAutomationId(copy, AutomationId("CopyValue"));
            copy.Click += (_, _) => CopyValue();
            var menu = new MenuFlyout();
            menu.Items.Add(copy);
            if (args.TryGetPosition(container, out var point))
            {
                menu.ShowAt(container, new FlyoutShowOptions { Position = point });
            }
            else
            {
                menu.ShowAt(container);
            }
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
            string?[] cells = [row.Name, row.ValueText, row.Category, row.Description];
            for (var column = 0; column < cells.Length; column++)
            {
                var block = PutText(grid, column, cells[column] ?? string.Empty);
                if (!string.IsNullOrEmpty(cells[column]))
                {
                    ToolTipService.SetToolTip(block, cells[column]);
                }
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
        private readonly StackPanel _content;
        private readonly ContentDialog _dialog;
        private readonly bool _switching;
        private bool _closed;

        public ServerSettingsDialog(
            FrameworkElement owner,
            DatabaseSession session,
            ServerSettingsSupportInfo support)
        {
            _owner = owner;
            _variables = support.Variables ? new SettingList(session, variables: true, _lifetime.Token) : null;
            _status = support.Status ? new SettingList(session, variables: false, _lifetime.Token) : null;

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

            var host = new Grid();
            foreach (var list in Lists)
            {
                host.Children.Add(list.Section);
                list.RefreshRequested += async (_, _) => await LoadAsync(list).ConfigureAwait(true);
            }

            _content = new StackPanel { Spacing = 12 };
            _content.Children.Add(_sections);
            _content.Children.Add(host);

            _dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Get("ServerSettingsTitle"),
                Content = _content,
                CloseButtonText = Strings.Get("Close"),
                DefaultButton = ContentDialogButton.Close,
            };
            // ContentDialog caps its width at 548 by default; Fit keeps the content inside the window.
            _dialog.Resources["ContentDialogMaxWidth"] = MaxContentWidth + FrameWidth;
            AutomationProperties.SetAutomationId(_dialog, "ServerSettingsDialog");

            // The bar's own first selection comes back through the handler while the dialog is still being built.
            _switching = true;
            _sections.SelectedItem = support.Variables ? _variablesItem : _statusItem;
            _switching = false;
            ShowSection(_sections.SelectedItem);
        }

        private IEnumerable<SettingList> Lists => new[] { _variables, _status }.OfType<SettingList>();

        public async Task ShowAsync()
        {
            var root = _owner.XamlRoot;
            Fit(root);
            root.Changed += OnRootChanged;
            try
            {
                var showing = WindowDialogs.ShowAsync(_dialog, _owner);
                foreach (var list in Lists)
                {
                    _ = LoadAsync(list);
                }

                await showing.ConfigureAwait(true);
            }
            finally
            {
                root.Changed -= OnRootChanged;
                _closed = true;
                _lifetime.Cancel();
                foreach (var list in Lists)
                {
                    list.Clear();
                }

                Dispose();
            }
        }

        public void Dispose() => _lifetime.Dispose();

        private async Task LoadAsync(SettingList list)
        {
            try
            {
                await list.LoadAsync().ConfigureAwait(true);
            }
            catch (OperationCanceledException)
            {
                // The dialog closed while the list was still on its way.
            }
            catch (ObjectDisposedException)
            {
                if (!_closed)
                {
                    _dialog.Hide();
                }
            }
        }

        private void OnRootChanged(XamlRoot sender, XamlRootChangedEventArgs args) => Fit(sender);

        // The template turns off the dialog's horizontal scrolling, so the content takes the window's width.
        private void Fit(XamlRoot root)
        {
            _content.Width = Math.Clamp(root.Size.Width - FrameWidth, MinContentWidth, MaxContentWidth);
            var listHeight = Math.Clamp(root.Size.Height - FrameHeight, MinListHeight, MaxListHeight);
            foreach (var list in Lists)
            {
                list.FitList(listHeight);
            }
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
