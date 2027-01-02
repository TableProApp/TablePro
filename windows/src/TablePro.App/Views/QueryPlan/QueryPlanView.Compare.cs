using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal sealed partial class QueryPlanView
{
    private readonly SelectorBarItem _compareItem = new() { IsEnabled = false };
    private readonly ComboBox _baselinePicker = new()
    {
        MinWidth = 200,
        MaxWidth = 300,
        VerticalAlignment = VerticalAlignment.Center,
        Visibility = Visibility.Collapsed,
    };

    private readonly ToggleButton _pinButton = new()
    {
        VerticalAlignment = VerticalAlignment.Center,
        Visibility = Visibility.Collapsed,
        Content = new FontIcon { Glyph = "\uE718", FontSize = 14 },
    };

    private readonly StackPanel _comparePanel = new()
    {
        Spacing = 12,
        Padding = new Thickness(12, 8, 12, 12),
    };

    private ScrollViewer _compareScroll = null!;
    private QueryPlanContext? _compareContext;
    private DatabaseSession? _compareSession;
    private QueryHistory? _compareHistory;

    // What is being saved, null with nothing on its way.
    private bool? _pinning;
    private IReadOnlyList<PlanSnapshotSummary> _baselines = [];
    private string? _selectedBaselineId;
    private CancellationTokenSource? _compareCancel;
    private bool _updatingBaselines;

    private bool ShowsCompare => ReferenceEquals(_modes.SelectedItem, _compareItem);

    private void InitializeCompare(Grid bar, Grid root)
    {
        _compareItem.Text = Strings.Get("PlanCompareMode");
        AutomationProperties.SetAutomationId(_compareItem, "PlanCompareMode");
        _modes.Items.Add(_compareItem);

        AutomationProperties.SetAutomationId(_baselinePicker, "PlanCompareBaseline");
        AutomationProperties.SetName(_baselinePicker, Strings.Get("PlanCompareBaselineName"));
        _baselinePicker.SelectionChanged += async (_, _) =>
        {
            if (_updatingBaselines)
            {
                return;
            }

            if (_baselinePicker.SelectedItem is ComboBoxItem { Tag: string id } && id != _selectedBaselineId)
            {
                _selectedBaselineId = id;
                UpdatePinButton();
                await LoadComparisonAsync().ConfigureAwait(true);
            }
        };

        AutomationProperties.SetAutomationId(_pinButton, "PlanComparePin");
        AutomationProperties.SetName(_pinButton, Strings.Get("PlanComparePin"));
        ToolTipService.SetToolTip(_pinButton, Strings.Get("PlanComparePin"));
        _pinButton.Click += async (_, _) => await TogglePinAsync().ConfigureAwait(true);

        bar.ColumnDefinitions.Insert(2, new ColumnDefinition { Width = GridLength.Auto });
        bar.ColumnDefinitions.Insert(3, new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(_baselinePicker, 2);
        Grid.SetColumn(_pinButton, 3);
        Grid.SetColumn(_summary, 4);
        bar.Children.Add(_baselinePicker);
        bar.Children.Add(_pinButton);

        _compareScroll = new ScrollViewer
        {
            Visibility = Visibility.Collapsed,
            HorizontalScrollMode = ScrollMode.Disabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            Content = _comparePanel,
        };
        AutomationProperties.SetAutomationId(_compareScroll, "PlanCompareView");
        AutomationProperties.SetName(_compareScroll, Strings.Get("PlanCompareMode"));
        Grid.SetRow(_compareScroll, 1);
        root.Children.Add(_compareScroll);
    }

    private void SetCompareContext(QueryPlanContext? context, DatabaseSession? session)
    {
        CancelCompare();
        _compareContext = context;
        _compareSession = session;
        _compareHistory = null;
        _baselines = [];
        _selectedBaselineId = null;
        _baselinePicker.Items.Clear();
        _comparePanel.Children.Clear();
        _compareItem.IsEnabled = context is not null;
        UpdatePinButton();
    }

    private void ClearCompare()
    {
        SetCompareContext(null, null);
        _baselinePicker.Visibility = Visibility.Collapsed;
        _pinButton.Visibility = Visibility.Collapsed;
        _compareScroll.Visibility = Visibility.Collapsed;
    }

    private void UpdateCompareVisibility(bool compare)
    {
        if (!compare)
        {
            CancelCompare();
        }

        _compareScroll.Visibility = compare ? Visibility.Visible : Visibility.Collapsed;
        _baselinePicker.Visibility = compare && _baselines.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        _pinButton.Visibility = compare && _selectedBaselineId is not null ? Visibility.Visible : Visibility.Collapsed;
        if (compare)
        {
            _ = LoadBaselinesAsync();
        }
    }

    private void CancelCompare()
    {
        _compareCancel?.Cancel();
        _compareCancel?.Dispose();
        _compareCancel = null;
    }

    private async Task LoadBaselinesAsync()
    {
        if (_compareContext is not { } context || _compareSession is not { } session)
        {
            return;
        }

        CancelCompare();
        var cancel = new CancellationTokenSource();
        _compareCancel = cancel;
        try
        {
            var saved = await context.Saved.ConfigureAwait(true);
            if (cancel.IsCancellationRequested || !ReferenceEquals(_compareContext, context))
            {
                return;
            }

            _compareHistory = saved.History;
            if (saved.History is not { } history)
            {
                if (saved.Outcome == PlanSaveOutcome.ConnectionNotSaved)
                {
                    ShowCompareNotice(Strings.Get("PlanCompareNotSavedTitle"), Strings.Get("PlanCompareConnectionNotSaved"));
                }
                else
                {
                    ShowCompareNotice(Strings.Get("PlanCompareUnavailableTitle"), Strings.Get("PlanCompareUnavailableBody"));
                }

                return;
            }

            var query = new PlanSnapshotQuery(
                context.Statement, context.DatabaseName, null, context.VariantId, context.Format, saved.Id);
            var loaded = await history.GetPlanSnapshotsAsync(
                    session,
                    query,
                    QueryPlanComparison.BaselineListLimit,
                    cancel.Token)
                .ConfigureAwait(true);
            if (cancel.IsCancellationRequested || !ReferenceEquals(_compareContext, context))
            {
                return;
            }

            _baselines = loaded;
            PopulateBaselinePicker();
            UpdateCompareChrome();
            if (_selectedBaselineId is null)
            {
                if (saved.Outcome == PlanSaveOutcome.Withheld)
                {
                    ShowCompareNotice(Strings.Get("PlanCompareNotSavedTitle"), Strings.Get("PlanCompareWithheld"));
                }
                else
                {
                    ShowCompareNotice(Strings.Get("PlanCompareEmptyTitle"), Strings.Get("PlanCompareNoEarlierRuns"));
                }

                return;
            }

            await LoadComparisonAsync().ConfigureAwait(true);
        }
        catch (OperationCanceledException)
        {
        }
        catch (ObjectDisposedException)
        {
        }
        catch (TableProException exception)
        {
            if (!cancel.IsCancellationRequested)
            {
                ShowCompareNotice(Strings.Get("PlanCompareUnavailableTitle"), Strings.Error(exception.Error));
            }
        }
    }

    private async Task LoadComparisonAsync()
    {
        if (_compareContext is not { } context
            || _compareHistory is not { } history
            || _selectedBaselineId is not { } baselineId)
        {
            return;
        }

        CancelCompare();
        var cancel = new CancellationTokenSource();
        _compareCancel = cancel;
        var token = cancel.Token;
        try
        {
            var baselineRaw = await history.GetPlanSnapshotRawTextAsync(baselineId, token).ConfigureAwait(true);
            if (token.IsCancellationRequested || _selectedBaselineId != baselineId)
            {
                return;
            }

            if (baselineRaw is null)
            {
                ShowCompareNotice(Strings.Get("PlanCompareUnavailableTitle"), Strings.Get("PlanCompareMissingSnapshot"));
                return;
            }

            var content = await Task
                .Run(() => QueryPlanComparison.Compare(context.Format, baselineRaw, context.RawText), token)
                .ConfigureAwait(true);
            if (token.IsCancellationRequested || _selectedBaselineId != baselineId)
            {
                return;
            }

            switch (content)
            {
                case PlanComparisonContent.Diff diff:
                    ShowStructuredDiff(diff.Value);
                    break;
                case PlanComparisonContent.RawText raw:
                    ShowRawDiff(raw.Lines, raw.Truncated);
                    break;
                default:
                    break;
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (ObjectDisposedException)
        {
        }
        catch (TableProException exception)
        {
            if (!token.IsCancellationRequested && _selectedBaselineId == baselineId)
            {
                ShowCompareNotice(Strings.Get("PlanCompareUnavailableTitle"), Strings.Error(exception.Error));
            }
        }
    }

    private async Task TogglePinAsync()
    {
        if (_compareHistory is not { } history || _selectedBaselineId is not { } baselineId)
        {
            return;
        }

        // One at a time, so two quick clicks are saved in their order. The button stays enabled: disabled, it would
        // lose the keyboard's focus.
        if (_pinning is not null)
        {
            UpdatePinButton();
            return;
        }

        var context = _compareContext;
        var pin = _pinButton.IsChecked == true;
        _pinning = pin;
        try
        {
            await history.SetPlanSnapshotPinnedAsync(baselineId, pin).ConfigureAwait(true);
            if (ReferenceEquals(_compareContext, context))
            {
                _baselines = QueryPlanComparison.WithPin(_baselines, baselineId, pin);
                PopulateBaselinePicker();
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (ObjectDisposedException)
        {
        }
        catch (TableProException exception)
        {
            if (_selectedBaselineId == baselineId)
            {
                ShowCompareNotice(Strings.Get("PlanComparePinFailed"), Strings.Error(exception.Error));
            }
        }
        finally
        {
            _pinning = null;
            UpdatePinButton();
        }
    }

    private void PopulateBaselinePicker()
    {
        _updatingBaselines = true;
        try
        {
            _baselinePicker.Items.Clear();
            foreach (var item in _baselines)
            {
                _baselinePicker.Items.Add(new ComboBoxItem
                {
                    Content = BaselineLabel(item),
                    Tag = item.Id,
                });
            }

            var selected = _selectedBaselineId is { } existing && _baselines.Any(b => b.Id == existing)
                ? existing
                : _baselines.Count > 0 ? _baselines[0].Id : null;
            _selectedBaselineId = selected;
            if (selected is not null)
            {
                for (var i = 0; i < _baselines.Count; i++)
                {
                    if (_baselines[i].Id == selected)
                    {
                        _baselinePicker.SelectedIndex = i;
                        break;
                    }
                }
            }

            UpdatePinButton();
        }
        finally
        {
            _updatingBaselines = false;
        }
    }

    private void UpdatePinButton()
    {
        var chosen = _selectedBaselineId is { } id ? _baselines.FirstOrDefault(b => b.Id == id) : null;
        _pinButton.IsChecked = _pinning ?? chosen?.IsPinned == true;
    }

    private void UpdateCompareChrome()
    {
        var compare = ShowsCompare;
        _baselinePicker.Visibility = compare && _baselines.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        _pinButton.Visibility = compare && _selectedBaselineId is not null ? Visibility.Visible : Visibility.Collapsed;
    }

    private void ShowCompareNotice(string title, string message)
    {
        _comparePanel.Children.Clear();
        _comparePanel.Children.Add(Heading(title, "SubtitleTextBlockStyle", "PlanCompareNotice"));
        _comparePanel.Children.Add(new TextBlock
        {
            Text = message,
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
        });
        Announce(Strings.Sentences(title, message));
    }

    private void ShowStructuredDiff(QueryPlanDiff diff)
    {
        var verdict = VerdictText(diff.Verdict);
        _comparePanel.Children.Clear();
        _comparePanel.Children.Add(Heading(verdict, "BodyStrongTextBlockStyle", "PlanCompareVerdict"));
        _comparePanel.Children.Add(Summary(diff.Summary));
        _comparePanel.Children.Add(
            Heading(Strings.Get("PlanCompareNodeChanges"), "BodyStrongTextBlockStyle", "PlanCompareNodes"));
        if (diff.NodeChanges.Count == 0)
        {
            _comparePanel.Children.Add(new TextBlock
            {
                Text = Strings.Get("PlanCompareNoNodeChanges"),
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
            });
        }

        foreach (var change in diff.NodeChanges)
        {
            _comparePanel.Children.Add(NodeChangeRow(change));
        }

        Announce(verdict);
    }

    private static TextBlock Heading(string text, string style, string automationId)
    {
        var heading = new TextBlock
        {
            Text = text,
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources[style],
        };
        AutomationProperties.SetHeadingLevel(heading, AutomationHeadingLevel.Level2);
        AutomationProperties.SetAutomationId(heading, automationId);
        return heading;
    }

    // Each row is a grid of its own with the same shares, so the columns line up and Narrator reads a row as one.
    private static StackPanel Summary(IReadOnlyList<PlanFieldChange> changes)
    {
        var rows = new StackPanel { Spacing = 4 };
        rows.Children.Add(SummaryRow(
            [
                Strings.Get("PlanCompareSummaryMetric"),
                Strings.Get("PlanCompareSummaryBaseline"),
                Strings.Get("PlanCompareSummaryCurrent"),
                Strings.Get("PlanCompareSummaryChange"),
            ],
            null,
            _ => "SecondaryCaptionTextBlockStyle"));
        foreach (var change in changes)
        {
            var title = FieldTitle(change.Field);
            var before = ValueText(change.Before, change.Unit);
            var after = ValueText(change.After, change.Unit);
            var delta = DeltaText(change);
            rows.Children.Add(SummaryRow(
                [title, before, after, delta ?? "-"],
                delta is null
                    ? Strings.Format("PlanCompareRowSame", title, before, after)
                    : Strings.Format("PlanCompareRowChanged", title, before, after, delta),
                column => column == 1 || (column == 3 && delta is null) ? "SecondaryTextBlockStyle" : "BodyTextBlockStyle"));
        }

        return rows;
    }

    private static Grid SummaryRow(string[] cells, string? spoken, Func<int, string> style)
    {
        var row = new Grid { ColumnSpacing = 16 };
        for (var column = 0; column < cells.Length; column++)
        {
            row.ColumnDefinitions.Add(new ColumnDefinition
            {
                Width = new GridLength(1, GridUnitType.Star),
                MinWidth = 120,
                MaxWidth = 168,
            });
            var cell = new TextBlock
            {
                Text = cells[column],
                TextWrapping = TextWrapping.Wrap,
                Style = (Style)Application.Current.Resources[style(column)],
            };
            Grid.SetColumn(cell, column);
            AutomationProperties.SetAccessibilityView(cell, AccessibilityView.Raw);
            row.Children.Add(cell);
        }

        if (spoken is not null)
        {
            AutomationProperties.SetName(row, spoken);
        }

        return row;
    }

    private static StackPanel NodeChangeRow(PlanNodeChange change)
    {
        var (glyph, name) = change.Kind switch
        {
            PlanNodeChangeKind.Added => ("+", "PlanCompareNodeAdded"),
            PlanNodeChangeKind.Removed => ("-", "PlanCompareNodeRemoved"),
            _ => ("~", "PlanCompareNodeChanged"),
        };
        var kind = Strings.Get(name);
        var row = new StackPanel { Spacing = 4 };
        var heading = new TextBlock { TextWrapping = TextWrapping.Wrap };
        heading.Inlines.Add(new Run { Text = $"{glyph} {kind} " });
        heading.Inlines.Add(new Run { Text = change.Operation, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold });
        if (change.Relation is { Length: > 0 } relation)
        {
            heading.Inlines.Add(new Run { Text = " " + relation });
        }

        AutomationProperties.SetName(heading, string.Join(' ', new[] { kind, change.Operation, change.Relation }
            .Where(part => !string.IsNullOrEmpty(part))));
        row.Children.Add(heading);
        foreach (var field in change.FieldChanges)
        {
            row.Children.Add(new TextBlock
            {
                Text = Strings.Format(
                    "PlanCompareFieldChange",
                    FieldTitle(field.Field),
                    ValueText(field.Before, field.Unit),
                    ValueText(field.After, field.Unit)),
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
                TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true,
                Margin = new Thickness(16, 0, 0, 0),
            });
        }

        return row;
    }

    private void ShowRawDiff(IReadOnlyList<PlanDiffLine> lines, bool truncated)
    {
        _comparePanel.Children.Clear();
        _comparePanel.Children.Add(new InfoBar
        {
            IsOpen = true,
            IsClosable = false,
            Severity = InfoBarSeverity.Informational,
            Message = Strings.Sentences(
                Strings.Get("PlanCompareRawNotice"),
                truncated ? Strings.Format("PlanCompareRawTruncated", QueryPlanComparison.MaximumComparedLines) : null),
        });
        var text = new TextBox
        {
            // First, or the box cuts the text at its first line break.
            AcceptsReturn = true,
            Text = string.Join('\n', lines.Select(line => (line.Kind switch
            {
                PlanDiffLineKind.Added => "+ ",
                PlanDiffLineKind.Removed => "- ",
                _ => "  ",
            }) + line.Text)),
            IsReadOnly = true,
            IsSpellCheckEnabled = false,
            TextWrapping = TextWrapping.NoWrap,
            FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
        };
        AutomationProperties.SetAutomationId(text, "PlanCompareText");
        AutomationProperties.SetName(text, Strings.Get("PlanCompareTextName"));
        _comparePanel.Children.Add(text);
    }

    // Narrator says what a comparison found, since it comes after the choice that asked for it.
    private void Announce(string message) =>
        (FrameworkElementAutomationPeer.FromElement(this) ?? FrameworkElementAutomationPeer.CreatePeerForElement(this))
            ?.RaiseNotificationEvent(
                AutomationNotificationKind.ActionCompleted,
                AutomationNotificationProcessing.ImportantMostRecent,
                message,
                "TableProPlanCompared");

    private static string BaselineLabel(PlanSnapshotSummary plan) => Strings.Format(
        plan.IsPinned ? "PlanComparePinnedBaseline" : "PlanCompareBaseline",
        plan.CapturedAt.ToLocalTime().ToString("g", CultureInfo.CurrentCulture),
        plan.ExecutionTime.TotalMilliseconds);

    private static string ValueText(PlanFieldValue? value, PlanUnit? unit) => value switch
    {
        PlanFieldValue.Text text => text.Value,
        PlanFieldValue.Number number => NumberText(number.Value, unit),
        _ => "-",
    };

    private static string NumberText(double value, PlanUnit? unit)
    {
        var number = QueryPlanComparison.Number(value, unit);
        return unit switch
        {
            PlanUnit.Milliseconds => Strings.Format("PlanCompareMilliseconds", number),
            PlanUnit.Bytes => Strings.Format("PlanCompareBytes", number),
            _ => number,
        };
    }

    private static string? DeltaText(PlanFieldChange change)
    {
        if (QueryPlanComparison.Delta(change) is not { } delta)
        {
            return null;
        }

        var text = (delta > 0 ? "+" : string.Empty) + NumberText(delta, change.Unit);
        return QueryPlanComparison.RatioToShow(change) is { } ratio
            ? Strings.Format("PlanCompareDeltaAndRatio", text, QueryPlanComparison.Ratio(ratio))
            : text;
    }

    private static string VerdictText(PlanVerdict verdict) => verdict switch
    {
        PlanVerdict.Slower slower => Strings.Format("PlanCompareVerdictSlower", QueryPlanComparison.Ratio(slower.Ratio)),
        PlanVerdict.Faster faster => Strings.Format("PlanCompareVerdictFaster", QueryPlanComparison.Ratio(faster.Ratio)),
        PlanVerdict.ShapeChanged => Strings.Get("PlanCompareVerdictShapeChanged"),
        PlanVerdict.ValuesChanged => Strings.Get("PlanCompareVerdictValuesChanged"),
        _ => Strings.Get("PlanCompareVerdictUnchanged"),
    };

    private static string FieldTitle(PlanField field) => field switch
    {
        PlanField.Summary summary => Strings.Get("PlanCompareSummary" + summary.Value),
        PlanField.Metric metric => Strings.Get("PlanCompareMetric" + metric.Value),
        PlanField.NamedProperty property => property.Key,
        _ => string.Empty,
    };
}
