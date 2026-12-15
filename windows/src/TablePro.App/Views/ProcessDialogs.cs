using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The server's sessions, read again on a refresh, and the action planned on the one selected (windows 0051).
internal static class ProcessDialogs
{
    private const double DialogWidth = 760;
    private const string MonoFont = "Cascadia Mono, Consolas, Courier New";

    // Null when closed, declined or another dialog holds the window; the plan runs only through the caller.
    public static Task<ProcessActionPlan?> PickAsync(FrameworkElement owner, DatabaseSession session)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(session);
        if (WindowDialogs.IsOpen(owner.XamlRoot))
        {
            return Task.FromResult<ProcessActionPlan?>(null);
        }

        IReadOnlyList<ProcessAction> actions;
        try
        {
            actions = session.ServerProcessActions();
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the menu was asked for.
            return Task.FromResult<ProcessActionPlan?>(null);
        }

        return actions.Count == 0
            ? Task.FromResult<ProcessActionPlan?>(null)
            : new Picker(owner, session, actions).ShowAsync();
    }

    // A refused statement or one that never answered, worded as a failed maintenance run is.
    public static async Task ShowOutcomeAsync(FrameworkElement owner, string title, ProcessOutcome outcome)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var message = outcome switch
        {
            ProcessOutcome.Failed failed => Strings.Error(failed.Error),
            ProcessOutcome.Unknown unknown =>
                Strings.Sentences(Strings.Error(unknown.Error), Strings.Get("ProcessUnknown")),
            _ => string.Empty,
        };
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get(title),
            Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowWhenFreeAsync(dialog, owner).ConfigureAwait(true);
    }

    private static string ActionKey(ProcessAction action) => action switch
    {
        ProcessAction.Cancel => "ProcessCancel",
        ProcessAction.Terminate => "ProcessTerminate",
        _ => "ProcessTerminate",
    };

    private static Brush SecondaryBrush => (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"];

    private sealed class Picker : IDisposable
    {
        private static readonly double[] ColumnWidths = [64, 96, 110, 110, 76];

        private readonly FrameworkElement _owner;
        private readonly DatabaseSession _session;
        private readonly List<ServerProcessInfo> _rows = [];
        private readonly CancellationTokenSource _lifetime = new();
        private readonly ContentDialog _dialog;
        private readonly ListView _list = new()
        {
            SelectionMode = ListViewSelectionMode.Single,
            MinHeight = 160,
            MaxHeight = 280,
            HorizontalAlignment = HorizontalAlignment.Stretch,
        };

        private readonly TextBlock _count = new() { VerticalAlignment = VerticalAlignment.Center };
        private readonly ProgressRing _busy = new()
        {
            IsActive = true,
            Width = 18,
            Height = 18,
            VerticalAlignment = VerticalAlignment.Center,
        };

        private readonly Button _refresh;
        private readonly InfoBar _notice = new()
        {
            IsClosable = false,
            IsOpen = false,
            Severity = InfoBarSeverity.Error,
        };
        private readonly TextBlock _empty;
        private readonly ComboBox _actionChoice;
        private readonly TextBlock _statement;
        private readonly TextBlock _hint;

        private ProcessActionPlan? _plan;
        private int _generation;
        private bool _updating;
        private bool _closed;

        public Picker(FrameworkElement owner, DatabaseSession session, IReadOnlyList<ProcessAction> actions)
        {
            _owner = owner;
            _session = session;
            _refresh = new Button { Content = Strings.Get("ProcessRefresh") };
            _empty = new TextBlock
            {
                Text = Strings.Get("ProcessEmpty"),
                TextWrapping = TextWrapping.Wrap,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 24, 0, 24),
                Foreground = SecondaryBrush,
                Visibility = Visibility.Collapsed,
            };
            _actionChoice = new ComboBox
            {
                Header = Strings.Get("ProcessActionLabel"),
                MinWidth = 220,
                IsEnabled = false,
            };
            foreach (var action in actions)
            {
                _actionChoice.Items.Add(new ComboBoxItem { Content = Strings.Get(ActionKey(action)), Tag = action });
            }

            _actionChoice.SelectedIndex = 0;
            _statement = new TextBlock
            {
                FontFamily = new FontFamily(MonoFont),
                TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true,
                Visibility = Visibility.Collapsed,
            };
            _hint = new TextBlock
            {
                Text = Strings.Get("ProcessHint"),
                TextWrapping = TextWrapping.Wrap,
                Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
                Foreground = SecondaryBrush,
            };

            AutomationProperties.SetAutomationId(_refresh, "ProcessRefresh");
            AutomationProperties.SetAutomationId(_count, "ProcessCount");
            AutomationProperties.SetLiveSetting(_count, AutomationLiveSetting.Polite);
            AutomationProperties.SetAutomationId(_notice, "ProcessNotice");
            AutomationProperties.SetAutomationId(_empty, "ProcessEmpty");
            AutomationProperties.SetAutomationId(_actionChoice, "ProcessActionChoice");
            AutomationProperties.SetAutomationId(_statement, "ProcessStatement");
            AutomationProperties.SetAutomationId(_hint, "ProcessHint");
            AutomationProperties.SetAutomationId(_list, "ProcessList");
            AutomationProperties.SetName(_list, Strings.Get("ProcessTitle"));

            _count.Text = Strings.Get("ProcessLoading");
            var top = new Grid { ColumnSpacing = 8 };
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.Children.Add(_count);
            Grid.SetColumn(_busy, 1);
            top.Children.Add(_busy);
            Grid.SetColumn(_refresh, 2);
            top.Children.Add(_refresh);

            var table = new StackPanel { Spacing = 4 };
            table.Children.Add(Header());
            table.Children.Add(_list);
            var actionsArea = new StackPanel { Spacing = 6 };
            actionsArea.Children.Add(_actionChoice);
            actionsArea.Children.Add(_hint);
            actionsArea.Children.Add(_statement);
            var root = new StackPanel { Spacing = 12, Width = DialogWidth };
            root.Children.Add(top);
            root.Children.Add(_notice);
            root.Children.Add(_empty);
            root.Children.Add(table);
            root.Children.Add(actionsArea);

            _dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Get("ProcessTitle"),
                Content = root,
                PrimaryButtonText = Strings.Get("ProcessRun"),
                PrimaryButtonStyle = (Style)Application.Current.Resources["AccentButtonStyle"],
                CloseButtonText = Strings.Get("Close"),
                DefaultButton = ContentDialogButton.Primary,
                IsPrimaryButtonEnabled = false,
            };
            _dialog.Resources["ContentDialogMaxWidth"] = DialogWidth + 48;
            AutomationProperties.SetAutomationId(_dialog, "ProcessDialog");

            _refresh.Click += async (_, _) => await LoadAsync().ConfigureAwait(true);
            _list.SelectionChanged += (_, _) =>
            {
                if (!_updating)
                {
                    OnSelectionChanged();
                }
            };
            _actionChoice.SelectionChanged += (_, _) =>
            {
                if (!_updating)
                {
                    Replan();
                }
            };
        }

        public async Task<ProcessActionPlan?> ShowAsync()
        {
            try
            {
                var showing = WindowDialogs.ShowAsync(_dialog, _owner);
                _ = LoadAsync();
                var result = await showing.ConfigureAwait(true);
                if (result == ContentDialogResult.Primary && _plan is { Gate: not SaveGate.Refuse } chosen)
                {
                    _plan = null;
                    return chosen;
                }

                return null;
            }
            finally
            {
                _closed = true;
                _lifetime.Cancel();
                _list.Items.Clear();
                _rows.Clear();
                Dispose();
            }
        }

        public void Dispose()
        {
            _lifetime.Dispose();
            _plan?.Dispose();
            _plan = null;
        }

        private async Task LoadAsync()
        {
            var generation = ++_generation;
            _busy.IsActive = true;
            _refresh.IsEnabled = false;
            _dialog.IsPrimaryButtonEnabled = false;
            _notice.IsOpen = false;
            if (_rows.Count == 0)
            {
                _count.Text = Strings.Get("ProcessLoading");
            }

            try
            {
                var listed = await _session.ServerProcessesAsync(_lifetime.Token).ConfigureAwait(true);
                if (_closed || generation != _generation)
                {
                    return;
                }

                Apply(listed);
            }
            catch (OperationCanceledException)
            {
                // The dialog closed while the list was still on its way.
            }
            catch (TableProException exception)
            {
                if (!_closed && generation == _generation)
                {
                    if (_rows.Count == 0)
                    {
                        _count.Text = string.Empty;
                    }

                    ShowNotice(Strings.Error(exception.Error));
                    OnSelectionChanged();
                }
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
                    _busy.IsActive = false;
                    _refresh.IsEnabled = true;
                }
            }
        }

        private void Apply(IReadOnlyList<ServerProcessInfo> listed)
        {
            var keep = _list.SelectedItem is ListViewItem { Tag: ServerProcessInfo current } ? current.Id : (long?)null;
            _updating = true;
            _list.SelectedIndex = -1;
            _list.Items.Clear();
            _rows.Clear();
            _rows.AddRange(listed);
            foreach (var process in listed)
            {
                _list.Items.Add(ProcessRow(process));
            }

            var index = keep is { } id ? _rows.FindIndex(process => process.Id == id) : -1;
            if (index >= 0)
            {
                _list.SelectedIndex = index;
            }

            _updating = false;
            _count.Text = Strings.Plural("ProcessCount", listed.Count, listed.Count);
            _empty.Visibility = listed.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
            _list.Visibility = listed.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
            OnSelectionChanged();
        }

        private void OnSelectionChanged()
        {
            _actionChoice.IsEnabled = _list.SelectedItem is ListViewItem { Tag: ServerProcessInfo };
            Replan();
        }

        private void Replan()
        {
            _plan?.Dispose();
            _plan = null;
            _dialog.IsPrimaryButtonEnabled = false;
            _statement.Visibility = Visibility.Collapsed;
            _statement.Text = string.Empty;
            _hint.Text = Strings.Get("ProcessHint");
            _hint.Visibility = Visibility.Visible;
            if (_list.SelectedItem is not ListViewItem { Tag: ServerProcessInfo process }
                || _actionChoice.SelectedItem is not ComboBoxItem { Tag: ProcessAction action })
            {
                return;
            }

            try
            {
                var planned = _session.PlanProcessAction(action, process.Id);
                _plan = planned;
                _statement.Text = planned.Statement + ";";
                _statement.Visibility = Visibility.Visible;
                _hint.Text = planned.Gate == SaveGate.Refuse ? Strings.Get("ProcessReadOnly") : string.Empty;
                _hint.Visibility = planned.Gate == SaveGate.Refuse ? Visibility.Visible : Visibility.Collapsed;
                _dialog.IsPrimaryButtonEnabled = planned.Gate != SaveGate.Refuse;
            }
            catch (TableProException exception)
            {
                _statement.Text = Strings.Error(exception.Error);
                _statement.Visibility = Visibility.Visible;
                _hint.Visibility = Visibility.Collapsed;
            }
            catch (ObjectDisposedException)
            {
                _hint.Visibility = Visibility.Collapsed;
                if (!_closed)
                {
                    _dialog.Hide();
                }
            }
        }

        private void ShowNotice(string message)
        {
            _notice.Message = message;
            // Narrator reads an InfoBar when it opens, not when its text changes.
            _notice.IsOpen = false;
            _notice.IsOpen = true;
        }

        private static Grid RowGrid()
        {
            var grid = new Grid { ColumnSpacing = 8 };
            foreach (var width in ColumnWidths)
            {
                grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(width) });
            }

            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            return grid;
        }

        private static Grid Header()
        {
            var grid = RowGrid();
            grid.Margin = new Thickness(12, 0, 12, 0);
            Put(grid, 0, "ProcessColumnId", caption: true);
            Put(grid, 1, "ProcessColumnUser", caption: true);
            Put(grid, 2, "ProcessColumnDatabase", caption: true);
            Put(grid, 3, "ProcessColumnState", caption: true);
            Put(grid, 4, "ProcessColumnDuration", caption: true);
            Put(grid, 5, "ProcessColumnQuery", caption: true);
            return grid;
        }

        private static ListViewItem ProcessRow(ServerProcessInfo process)
        {
            var grid = RowGrid();
            PutText(grid, 0, process.Id.ToString(CultureInfo.InvariantCulture));
            PutText(grid, 1, process.User ?? string.Empty);
            PutText(grid, 2, process.Database ?? string.Empty);
            PutText(grid, 3, process.State ?? string.Empty);
            PutText(
                grid,
                4,
                process.Seconds is { } seconds ? Strings.Format("ProcessSeconds", seconds) : string.Empty);
            var query = PutText(grid, 5, process.Query ?? string.Empty, mono: true);
            if (!string.IsNullOrEmpty(process.Query))
            {
                ToolTipService.SetToolTip(query, process.Query);
            }

            var item = new ListViewItem
            {
                Content = grid,
                Tag = process,
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Padding = new Thickness(8, 6, 8, 6),
            };
            AutomationProperties.SetName(item, RowName(process));
            return item;
        }

        private static string RowName(ServerProcessInfo process)
        {
            List<string> parts = [Strings.Format("ProcessSession", process.Id)];
            foreach (var part in new[]
                     {
                         process.User,
                         process.Database,
                         process.State,
                         process.Seconds is { } seconds ? Strings.Format("ProcessSeconds", seconds) : null,
                         process.Query,
                     })
            {
                if (!string.IsNullOrEmpty(part))
                {
                    parts.Add(part);
                }
            }

            return Strings.List(parts);
        }

        private static TextBlock Put(Grid grid, int column, string key, bool caption = false) =>
            PutText(grid, column, Strings.Get(key), caption: caption);

        private static TextBlock PutText(Grid grid, int column, string text, bool mono = false, bool caption = false)
        {
            var block = new TextBlock
            {
                Text = text,
                TextTrimming = TextTrimming.CharacterEllipsis,
                TextWrapping = TextWrapping.NoWrap,
                VerticalAlignment = VerticalAlignment.Center,
            };
            if (mono)
            {
                block.FontFamily = new FontFamily(MonoFont);
            }

            if (caption)
            {
                block.Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"];
                block.Foreground = SecondaryBrush;
            }

            Grid.SetColumn(block, column);
            grid.Children.Add(block);
            return block;
        }
    }
}
