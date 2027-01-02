using System.Globalization;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// IsCurrent is false once the page or the focused cell has changed under the flyout.
internal sealed record CellEditRequest(
    DataGridView Grid,
    EditColumn Column,
    string Text,
    Func<bool> IsCurrent,
    Action<CellEdit> Commit);

// Built for each use: a flyout keeps the window it first opened in (microsoft/microsoft-ui-xaml#10207).
internal static class CellEditorFlyouts
{
    // A WinRT date starts in 1601 and the calendar lays out whole weeks around a date, so it stays well inside that.
    private const int FirstCalendarYear = 1800;
    private const int LastCalendarYear = 9000;

    private const double MaxChoicesHeight = 320;

    // As macOS opens them: a boolean toggles at once; an enum, a set, a date or a time opens its own editor.
    public static void Open(CellEditor editor, CellEditRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        switch (editor)
        {
            case CellEditor.Toggle:
                request.Commit(CellEditors.Toggled(request.Text));
                break;
            case CellEditor.Choice:
                ShowChoice(request);
                break;
            case CellEditor.Choices:
                ShowChoices(request);
                break;
            case CellEditor.Date:
                ShowDate(request);
                break;
            case CellEditor.Time:
                ShowTime(request);
                break;
            case CellEditor.Timestamp:
                ShowTimestamp(request);
                break;
            default:
                break;
        }
    }

    public static void ShowChoice(CellEditRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var menu = new MenuFlyout();
        var labels = request.Column.Labels;
        for (var index = 0; index < labels.Count; index++)
        {
            var label = labels[index];
            var item = new RadioMenuFlyoutItem
            {
                // An empty label has no text of its own to show.
                Text = label.Length == 0 ? Strings.Get("GridMenuEmpty") : label,
                GroupName = "CellChoice",
                IsChecked = string.Equals(label, request.Text, StringComparison.Ordinal),
            };
            AutomationProperties.SetAutomationId(item, ChoiceId(index));
            item.Click += (_, _) => Commit(request, label);
            menu.Items.Add(item);
        }

        AddEditAsText(menu, request);
        ShowMenu(menu, request.Grid);
    }

    // Stays open while labels are ticked; Done writes them all as one edit.
    public static void ShowChoices(CellEditRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var labels = request.Column.Labels;
        var members = CellEditors.Members(request.Text, labels);
        var boxes = new List<CheckBox>(labels.Count);
        var choices = new StackPanel { Padding = new Thickness(0, 0, 16, 0) };
        for (var index = 0; index < labels.Count; index++)
        {
            var box = new CheckBox { Content = labels[index], IsChecked = members.Contains(labels[index]) };
            AutomationProperties.SetAutomationId(box, ChoiceId(index));
            boxes.Add(box);
            choices.Children.Add(box);
        }

        // The labels scroll, so Done stays on screen under a long list.
        var list = new ScrollViewer
        {
            Content = choices,
            MaxHeight = MaxChoicesHeight,
            XYFocusKeyboardNavigation = XYFocusKeyboardNavigationMode.Enabled,
        };
        AutomationProperties.SetAutomationId(list, "CellChoices");
        AutomationProperties.SetName(list, request.Column.Name);
        var flyout = new Flyout();
        var done = AccentButton("CellChoicesDone", () =>
        {
            var chosen = labels.Where((_, index) => boxes[index].IsChecked == true).ToHashSet(StringComparer.Ordinal);
            flyout.Hide();
            if (CellEditors.WithMembers(request.Text, labels, chosen) is { } text)
            {
                Commit(request, text);
            }
        });
        flyout.Content = Stacked(list, Buttons(EditAsTextButton(flyout, request), done));
        flyout.Opened += (_, _) => boxes[0].Focus(FocusState.Programmatic);
        ShowFlyout(flyout, request.Grid);
    }

    // Picking a day writes it; the value's own day, already selected, changes nothing.
    public static void ShowDate(CellEditRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var value = CellEditors.DateOf(request.Text);
        var calendar = Calendar(request.Column.Name, value);
        var flyout = new Flyout();
        calendar.SelectedDatesChanged += (_, args) =>
        {
            if (args.AddedDates.Count == 0)
            {
                return;
            }

            var picked = Day(args.AddedDates[0]);
            if (picked != value)
            {
                flyout.Hide();
                Commit(request, CellEditors.WithDate(request.Text, picked));
            }
        };
        flyout.Content = Stacked(calendar, Buttons(EditAsTextButton(flyout, request)));
        flyout.Opened += (_, _) => calendar.Focus(FocusState.Programmatic);
        ShowFlyout(flyout, request.Grid);
    }

    public static void ShowTime(CellEditRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var picker = TimeOfDay(request.Column.Name, CellEditors.TimeOf(request.Text));
        var flyout = new Flyout();
        var set = SetButton(() =>
        {
            if (picker.SelectedTime is { } time)
            {
                flyout.Hide();
                var today = DateOnly.FromDateTime(DateTime.Now);
                Commit(request, CellEditors.WithTime(request.Text, time.Hours, time.Minutes, LocalOffset(request, today, time)));
            }
        });
        flyout.Content = Stacked(picker, Buttons(EditAsTextButton(flyout, request), set));
        flyout.Opened += (_, _) => picker.Focus(FocusState.Programmatic);
        ShowFlyout(flyout, request.Grid);
    }

    // A value with no date or time to show opens on today and now, so Set always has both to write.
    public static void ShowTimestamp(CellEditRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var today = DateOnly.FromDateTime(DateTime.Now);
        var calendar = Calendar(request.Column.Name, CellEditors.DateOf(request.Text) ?? today);
        var picker = TimeOfDay(request.Column.Name, CellEditors.TimeOf(request.Text));
        var flyout = new Flyout();
        var set = SetButton(() =>
        {
            if (calendar.SelectedDates.Count > 0 && picker.SelectedTime is { } time)
            {
                var day = Day(calendar.SelectedDates[0]);
                flyout.Hide();
                Commit(request, CellEditors.WithDateAndTime(request.Text, day, time.Hours, time.Minutes, LocalOffset(request, day, time)));
            }
        });
        set.IsEnabled = calendar.SelectedDates.Count > 0;
        calendar.SelectedDatesChanged += (_, _) => set.IsEnabled = calendar.SelectedDates.Count > 0;
        flyout.Content = Stacked(calendar, picker, Buttons(EditAsTextButton(flyout, request), set));
        flyout.Opened += (_, _) => calendar.Focus(FocusState.Programmatic);
        ShowFlyout(flyout, request.Grid);
    }

    public static void ShowForeignKey(
        CellEditRequest request,
        ForeignKeyTarget target,
        string? currentValue,
        Func<string, IReadOnlyList<string>?, CancellationToken, Task<ForeignKeyLookupResult>> lookup)
    {
        ArgumentNullException.ThrowIfNull(request);
        ArgumentNullException.ThrowIfNull(target);
        ArgumentNullException.ThrowIfNull(lookup);

        var flyout = new Flyout();
        var closed = false;
        var generation = 0;
        var acceptsTypedKey = true;
        string? renderedTerm = null;
        List<string>? chosenLabels = null;
        IReadOnlyList<ForeignKeyLookupColumn> availableColumns = [];
        IReadOnlyList<string> selectedLabels = [];
        IReadOnlyList<ForeignKeyPickerEntry> entries = [];
        CancellationTokenSource? pending = null;

        var debounce = request.Grid.DispatcherQueue.CreateTimer();
        debounce.Interval = TimeSpan.FromMilliseconds(200);
        debounce.IsRepeating = false;

        var titleText = new TextBlock
        {
            Text = target.RefTable.Schema is { } schema ? schema + "." + target.RefTable.Name : target.RefTable.Name,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        var subtitleText = new TextBlock
        {
            Text = target.Column + " -> " + target.RefColumn,
            FontSize = 12,
            Opacity = 0.7,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        var ring = new ProgressRing { Width = 16, Height = 16, IsActive = false, Visibility = Visibility.Collapsed };
        var header = new Grid { ColumnSpacing = 8 };
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        header.Children.Add(new StackPanel { Children = { titleText, subtitleText } });
        Grid.SetColumn(ring, 1);
        ring.VerticalAlignment = VerticalAlignment.Center;
        header.Children.Add(ring);

        var search = new TextBox
        {
            PlaceholderText = Strings.Get("CellFkSearchPlaceholder"),
            IsSpellCheckEnabled = false,
        };
        AutomationProperties.SetName(search, Strings.Get("CellFkSearchPlaceholder"));
        AutomationProperties.SetAutomationId(search, "CellFkSearch");

        var list = new ListView
        {
            MaxHeight = 220,
            SelectionMode = ListViewSelectionMode.Single,
            IsItemClickEnabled = true,
        };
        AutomationProperties.SetAutomationId(list, "CellFkList");
        AutomationProperties.SetName(list, target.RefTable.Name);

        var message = new TextBlock { FontSize = 12, TextWrapping = TextWrapping.Wrap, Visibility = Visibility.Collapsed };
        var retry = new Button { Content = Strings.Get("CellFkRetry"), Visibility = Visibility.Collapsed };
        AutomationProperties.SetAutomationId(retry, "CellFkRetry");
        var statusRow = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Visibility = Visibility.Collapsed };
        statusRow.Children.Add(message);
        statusRow.Children.Add(retry);

        var capBadge = new TextBlock
        {
            Text = Strings.Get("CellFkFirstFifty"),
            FontSize = 11,
            Opacity = 0.7,
            VerticalAlignment = VerticalAlignment.Center,
            Visibility = Visibility.Collapsed,
        };

        var displayButton = new DropDownButton
        {
            Content = Strings.Format("CellFkDisplayFormat", Strings.Get("CellFkDisplayNone")),
            Visibility = Visibility.Collapsed,
        };
        AutomationProperties.SetAutomationId(displayButton, "CellFkDisplay");
        var displayMenu = new MenuFlyout();
        displayButton.Flyout = displayMenu;

        var monoFont = new FontFamily("Cascadia Mono, Consolas, Courier New");

        void CancelPending()
        {
            pending?.Cancel();
            pending = null;
        }

        void CommitEntry(ForeignKeyPickerEntry entry)
        {
            var value = entry switch
            {
                ForeignKeyPickerEntry.Literal literal => literal.Value,
                ForeignKeyPickerEntry.Row row => row.Key,
                _ => null,
            };
            if (value is null)
            {
                return;
            }

            flyout.Hide();
            Commit(request, value);
        }

        void RenderEntries(IReadOnlyList<ForeignKeyLookupRow> rows, string term)
        {
            renderedTerm = term;
            entries = ForeignKeyPicker.BuildEntries(rows, term, acceptsTypedKey);
            list.Items.Clear();
            foreach (var entry in entries)
            {
                UIElement content = entry switch
                {
                    ForeignKeyPickerEntry.Literal literal => new TextBlock
                    {
                        Text = Strings.Format("CellFkUseLiteral", literal.Value),
                        FontStyle = Windows.UI.Text.FontStyle.Italic,
                    },
                    ForeignKeyPickerEntry.Row row => BuildRowContent(row),
                    _ => new TextBlock(),
                };
                list.Items.Add(new ListViewItem { Content = content, Tag = entry });
            }

            var selected = ForeignKeyPicker.DefaultSelectionIndex(entries, term, currentValue);
            list.SelectedIndex = selected;
            if (selected >= 0)
            {
                list.ScrollIntoView(list.Items[selected]);
            }
        }

        UIElement BuildRowContent(ForeignKeyPickerEntry.Row row)
        {
            var grid = new Grid { ColumnSpacing = 8 };
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var keyText = new TextBlock
            {
                Text = row.Key,
                FontFamily = monoFont,
                VerticalAlignment = VerticalAlignment.Center,
            };
            grid.Children.Add(keyText);
            if (row.Label is { } label)
            {
                var labelText = new TextBlock
                {
                    Text = label,
                    Opacity = 0.75,
                    TextTrimming = TextTrimming.CharacterEllipsis,
                    VerticalAlignment = VerticalAlignment.Center,
                };
                Grid.SetColumn(labelText, 1);
                grid.Children.Add(labelText);
            }

            if (currentValue is not null && string.Equals(row.Key, currentValue, StringComparison.Ordinal))
            {
                var check = new SymbolIcon(Symbol.Accept);
                Grid.SetColumn(check, 2);
                grid.Children.Add(check);
            }

            return grid;
        }

        void UpdateDisplaySummary()
        {
            var summary = ForeignKeyPicker.LabelSummary(selectedLabels, Strings.Get("CellFkDisplayNone"));
            displayButton.Content = Strings.Format("CellFkDisplayFormat", summary);
            displayButton.Visibility = availableColumns.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        void ShowStatus(string text, bool showRetry)
        {
            message.Text = text;
            message.Visibility = Visibility.Visible;
            retry.Visibility = showRetry ? Visibility.Visible : Visibility.Collapsed;
            statusRow.Visibility = Visibility.Visible;
        }

        async Task RunLookupAsync()
        {
            if (closed)
            {
                return;
            }

            CancelPending();
            var cts = new CancellationTokenSource();
            pending = cts;
            var thisGen = ++generation;
            var term = search.Text;
            ring.IsActive = true;
            ring.Visibility = Visibility.Visible;
            statusRow.Visibility = Visibility.Collapsed;
            capBadge.Visibility = Visibility.Collapsed;

            try
            {
                var result = await lookup(term, chosenLabels, cts.Token).ConfigureAwait(true);
                if (closed || thisGen != generation || cts.IsCancellationRequested)
                {
                    return;
                }

                switch (result)
                {
                    case ForeignKeyLookupResult.Rows found:
                        availableColumns = found.Columns;
                        selectedLabels = found.SelectedLabels;
                        acceptsTypedKey = found.AcceptsTypedKey;
                        capBadge.Visibility = found.Limited ? Visibility.Visible : Visibility.Collapsed;
                        UpdateDisplaySummary();
                        RenderEntries(found.Items, term);
                        if (entries.Count == 0)
                        {
                            ShowStatus(Strings.Get("CellFkNoMatches"), showRetry: false);
                        }

                        break;
                    case ForeignKeyLookupResult.TermNotSearchable unsearchable:
                        availableColumns = unsearchable.Columns;
                        selectedLabels = unsearchable.SelectedLabels;
                        acceptsTypedKey = unsearchable.AcceptsTypedKey;
                        UpdateDisplaySummary();
                        RenderEntries([], term);
                        ShowStatus(Strings.Get("CellFkUnsearchable"), showRetry: false);
                        break;
                }
            }
            catch (OperationCanceledException)
            {
            }
            catch (TableProException)
            {
                if (!closed && thisGen == generation)
                {
                    RenderEntries([], term);
                    ShowStatus(Strings.Get("CellFkLoadFailed"), showRetry: true);
                }
            }
            finally
            {
                if (ReferenceEquals(pending, cts))
                {
                    pending = null;
                }

                cts.Dispose();
                if (!closed && thisGen == generation)
                {
                    ring.IsActive = false;
                    ring.Visibility = Visibility.Collapsed;
                }
            }
        }

        displayMenu.Opening += (_, _) =>
        {
            displayMenu.Items.Clear();
            foreach (var column in availableColumns)
            {
                var item = new ToggleMenuFlyoutItem
                {
                    Text = column.Name,
                    IsChecked = selectedLabels.Contains(column.Name, StringComparer.Ordinal),
                };
                item.Click += async (_, _) =>
                {
                    var next = new HashSet<string>(selectedLabels, StringComparer.Ordinal);
                    if (item.IsChecked)
                    {
                        next.Add(column.Name);
                    }
                    else
                    {
                        next.Remove(column.Name);
                    }

                    chosenLabels = [.. availableColumns.Select(c => c.Name).Where(next.Contains)];
                    await RunLookupAsync().ConfigureAwait(true);
                };
                displayMenu.Items.Add(item);
            }

            if (availableColumns.Count > 0)
            {
                displayMenu.Items.Add(new MenuFlyoutSeparator());
            }

            var keysOnly = new MenuFlyoutItem { Text = Strings.Get("CellFkShowOnlyKeys") };
            keysOnly.Click += async (_, _) =>
            {
                chosenLabels = [];
                await RunLookupAsync().ConfigureAwait(true);
            };
            displayMenu.Items.Add(keysOnly);
        };

        debounce.Tick += async (_, _) => await RunLookupAsync().ConfigureAwait(true);
        search.TextChanged += (_, _) =>
        {
            debounce.Stop();
            debounce.Start();
        };
        retry.Click += async (_, _) => await RunLookupAsync().ConfigureAwait(true);
        list.ItemClick += (_, args) =>
        {
            if (list.Items.OfType<ListViewItem>()
                .FirstOrDefault(item => ReferenceEquals(item.Content, args.ClickedItem))?.Tag is ForeignKeyPickerEntry tagged)
            {
                CommitEntry(tagged);
            }
        };
        search.KeyDown += async (_, args) =>
        {
            if (args.Key == Windows.System.VirtualKey.Down && entries.Count > 0)
            {
                args.Handled = true;
                list.SelectedIndex = Math.Min(entries.Count - 1, list.SelectedIndex + 1);
                if (list.SelectedIndex >= 0)
                {
                    list.ScrollIntoView(list.Items[list.SelectedIndex]);
                }
            }
            else if (args.Key == Windows.System.VirtualKey.Up && entries.Count > 0)
            {
                args.Handled = true;
                list.SelectedIndex = Math.Max(0, list.SelectedIndex - 1);
                if (list.SelectedIndex >= 0)
                {
                    list.ScrollIntoView(list.Items[list.SelectedIndex]);
                }
            }
            else if (args.Key == Windows.System.VirtualKey.Enter)
            {
                args.Handled = true;
                if (debounce.IsRunning || !string.Equals(renderedTerm, search.Text, StringComparison.Ordinal))
                {
                    debounce.Stop();
                    await RunLookupAsync().ConfigureAwait(true);
                    return;
                }

                if (pending is not null)
                {
                    return;
                }

                if (list.SelectedItem is ListViewItem selectedItem && selectedItem.Tag is ForeignKeyPickerEntry selectedEntry)
                {
                    CommitEntry(selectedEntry);
                }
                else if (acceptsTypedKey && !string.IsNullOrWhiteSpace(search.Text))
                {
                    flyout.Hide();
                    Commit(request, search.Text.Trim());
                }
            }
            else if (args.Key == Windows.System.VirtualKey.Escape)
            {
                args.Handled = true;
                flyout.Hide();
            }
        };

        var footerLeft = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        footerLeft.Children.Add(displayButton);
        footerLeft.Children.Add(capBadge);
        var footerRight = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        if (request.Column.Nullable)
        {
            var setNull = new Button { Content = Strings.Get("CellFkSetNull") };
            AutomationProperties.SetAutomationId(setNull, "CellFkSetNull");
            setNull.Click += (_, _) =>
            {
                flyout.Hide();
                if (request.IsCurrent())
                {
                    request.Commit(CellEdit.Null.Instance);
                }
            };
            footerRight.Children.Add(setNull);
        }

        footerRight.Children.Add(EditAsTextButton(flyout, request));
        var footer = new Grid { ColumnSpacing = 8 };
        footer.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        footer.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        footer.Children.Add(footerLeft);
        Grid.SetColumn(footerRight, 1);
        footer.Children.Add(footerRight);

        var root = new StackPanel { Spacing = 8, Width = 360 };
        root.Children.Add(header);
        root.Children.Add(search);
        root.Children.Add(statusRow);
        root.Children.Add(list);
        root.Children.Add(footer);
        flyout.Content = root;

        flyout.Opened += async (_, _) =>
        {
            search.Focus(FocusState.Programmatic);
            await RunLookupAsync().ConfigureAwait(true);
        };
        flyout.Closed += (_, _) =>
        {
            closed = true;
            debounce.Stop();
            CancelPending();
        };
        ShowFlyout(flyout, request.Grid);
    }

    private static void Commit(CellEditRequest request, string text)
    {
        if (request.IsCurrent())
        {
            request.Commit(new CellEdit.Text(text));
        }
    }

    // A new value with an offset takes this machine's on the day and hour picked; a skipped or repeated hour, standard.
    private static TimeSpan? LocalOffset(CellEditRequest request, DateOnly day, TimeSpan time) =>
        request.Column.NeedsOffset
            ? TimeZoneInfo.Local.GetUtcOffset(
                day.ToDateTime(new TimeOnly(time.Hours, time.Minutes), DateTimeKind.Local))
            : null;

    private static string ChoiceId(int index) => "CellChoice" + index.ToString(CultureInfo.InvariantCulture);

    private static CalendarView Calendar(string column, DateOnly? value)
    {
        var calendar = new CalendarView { SelectionMode = CalendarViewSelectionMode.Single };
        AutomationProperties.SetAutomationId(calendar, "CellDatePicker");
        AutomationProperties.SetName(calendar, Strings.Format("CellDateName", column));
        if (value is { Year: >= FirstCalendarYear and <= LastCalendarYear } date)
        {
            var shown = Noon(date);
            // The calendar spans a century either side of today until told otherwise.
            if (shown < calendar.MinDate)
            {
                calendar.MinDate = Noon(new DateOnly(date.Year, 1, 1));
            }

            if (shown > calendar.MaxDate)
            {
                calendar.MaxDate = Noon(new DateOnly(date.Year, 12, 31));
            }

            calendar.SelectedDates.Add(shown);
            calendar.SetDisplayDate(shown);
        }

        return calendar;
    }

    // Noon, so a clock change at midnight cannot move the day the calendar shows.
    private static DateTimeOffset Noon(DateOnly date) => new(date.ToDateTime(new TimeOnly(12, 0)));

    // The calendar works in local time.
    private static DateOnly Day(DateTimeOffset date) => DateOnly.FromDateTime(date.ToLocalTime().DateTime);

    private static TimePicker TimeOfDay(string column, TimeOnly? value)
    {
        var time = value ?? TimeOnly.FromDateTime(DateTime.Now);
        var picker = new TimePicker { SelectedTime = new TimeSpan(time.Hour, time.Minute, 0) };
        AutomationProperties.SetAutomationId(picker, "CellTimePicker");
        AutomationProperties.SetName(picker, Strings.Format("CellTimeName", column));
        return picker;
    }

    private static StackPanel Stacked(params UIElement[] children)
    {
        var panel = new StackPanel { Spacing = 12 };
        foreach (var child in children)
        {
            panel.Children.Add(child);
        }

        return panel;
    }

    private static StackPanel Buttons(params Button[] buttons)
    {
        var row = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 8,
            HorizontalAlignment = HorizontalAlignment.Right,
        };
        foreach (var button in buttons)
        {
            row.Children.Add(button);
        }

        return row;
    }

    private static Button SetButton(Action set) => AccentButton("CellSetValue", set);

    private static Button AccentButton(string text, Action act)
    {
        var button = new Button
        {
            Content = Strings.Get(text),
            Style = (Style)Application.Current.Resources["AccentButtonStyle"],
        };
        AutomationProperties.SetAutomationId(button, text);
        button.Click += (_, _) => act();
        return button;
    }

    private static Button EditAsTextButton(Flyout flyout, CellEditRequest request)
    {
        var button = new Button { Content = Strings.Get("CellEditAsText") };
        AutomationProperties.SetAutomationId(button, "CellEditAsText");
        var editAsText = EditAsTextOnClose(flyout, request);
        button.Click += (_, _) => editAsText();
        return button;
    }

    private static void AddEditAsText(MenuFlyout menu, CellEditRequest request)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get("CellEditAsText") };
        AutomationProperties.SetAutomationId(item, "CellEditAsText");
        var editAsText = EditAsTextOnClose(menu, request);
        item.Click += (_, _) => editAsText();
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(item);
    }

    // Opened before the flyout gives focus back to the grid, the TextBox would lose focus at once and close.
    private static Action EditAsTextOnClose(FlyoutBase flyout, CellEditRequest request)
    {
        var asked = false;
        var queued = false;
        void Queue()
        {
            if (queued)
            {
                return;
            }

            queued = true;
            request.Grid.DispatcherQueue.TryEnqueueUi(DispatcherQueuePriority.Low, () =>
            {
                if (request.IsCurrent())
                {
                    request.Grid.BeginTextEdit();
                }
            });
        }

        flyout.Closed += (_, _) =>
        {
            if (asked)
            {
                Queue();
            }
        };
        return () =>
        {
            asked = true;
            if (flyout.IsOpen)
            {
                flyout.Hide();
            }
            else
            {
                Queue();
            }
        };
    }

    // At the cell, as a menu opened from the keyboard goes: under it, left edges aligned.
    private static void ShowMenu(MenuFlyout menu, DataGridView grid)
    {
        grid.ScrollIntoView(grid.FocusedRow, grid.FocusedColumn);
        var at = grid.FocusedCellMenuPoint() is { } point ? new FlyoutShowOptions { Position = point } : null;
        GridMenus.Show(menu, grid, at);
    }

    private static void ShowFlyout(Flyout flyout, DataGridView grid)
    {
        grid.ScrollIntoView(grid.FocusedRow, grid.FocusedColumn);
        var options = new FlyoutShowOptions { Placement = FlyoutPlacementMode.BottomEdgeAlignedLeft };
        if (grid.FocusedCellMenuPoint() is { } point)
        {
            options.Position = point;
        }

        flyout.ShowAt(grid, options);
    }
}
