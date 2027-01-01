using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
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
            HorizontalScrollMode = ScrollMode.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            Content = _comparePanel,
        };
        AutomationProperties.SetAutomationId(_compareScroll, "PlanCompareView");
        AutomationProperties.SetName(_compareScroll, Strings.Get("PlanCompareMode"));
        Grid.SetRow(_compareScroll, 1);
        root.Children.Add(_compareScroll);
    }

    private void SetCompareContext(
        QueryPlanContext? context,
        DatabaseSession? session,
        QueryHistory? history)
    {
        CancelCompare();
        _compareContext = context;
        _compareSession = session;
        _compareHistory = history;
        _baselines = [];
        _selectedBaselineId = null;
        _baselinePicker.Items.Clear();
        _comparePanel.Children.Clear();
        _compareItem.IsEnabled = context is not null && session is not null;
        UpdatePinButton();
    }

    private void ClearCompare()
    {
        SetCompareContext(null, null, null);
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

        if (_compareHistory is not { } history)
        {
            ShowCompareNotice(Strings.Get("PlanCompareUnavailableTitle"), Strings.Get("PlanCompareUnavailableBody"));
            return;
        }

        CancelCompare();
        var cancel = new CancellationTokenSource();
        _compareCancel = cancel;
        try
        {
            var query = new PlanSnapshotQuery(
                context.Statement,
                context.DatabaseName,
                context.SchemaName,
                context.VariantKey,
                context.Format,
                context.StoredSnapshotId);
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
                var body = context.SaveSkipped
                    ? Strings.Get("PlanCompareNotSaved")
                    : Strings.Get("PlanCompareNoEarlierRuns");
                ShowCompareNotice(Strings.Get("PlanCompareEmptyTitle"), body);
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

            var currentRaw = _raw.Text;
            var content = await Task.Run(() => QueryPlanComparison.Compare(context.Format, baselineRaw, currentRaw), token)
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

        var pin = _pinButton.IsChecked == true;
        try
        {
            await history.SetPlanSnapshotPinnedAsync(baselineId, pin).ConfigureAwait(true);
            if (_selectedBaselineId != baselineId)
            {
                return;
            }

            _baselines = [.. _baselines.Select(item => item.Id == baselineId ? item with { IsPinned = pin } : item)];
            PopulateBaselinePicker();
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
                UpdatePinButton();
                ShowCompareNotice(Strings.Get("PlanCompareUnavailableTitle"), Strings.Error(exception.Error));
            }
        }
    }

    private void PopulateBaselinePicker()
    {
        _updatingBaselines = true;
        try
        {
            _baselinePicker.Items.Clear();
            var pinnedLabel = Strings.Get("PlanComparePinnedPrefix");
            foreach (var item in _baselines)
            {
                _baselinePicker.Items.Add(new ComboBoxItem
                {
                    Content = QueryPlanComparison.FormatBaselineLabel(item, pinnedLabel),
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
        _pinButton.IsChecked = chosen?.IsPinned == true;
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
        _comparePanel.Children.Add(new TextBlock
        {
            Text = title,
            Style = (Style)Application.Current.Resources["SubtitleTextBlockStyle"],
        });
        _comparePanel.Children.Add(new TextBlock
        {
            Text = message,
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
        });
    }

    private void ShowStructuredDiff(QueryPlanDiff diff)
    {
        _comparePanel.Children.Clear();
        _comparePanel.Children.Add(new TextBlock
        {
            Text = VerdictText(diff.Verdict),
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            TextWrapping = TextWrapping.Wrap,
        });
        _comparePanel.Children.Add(BuildSummaryGrid(diff.Summary));
        _comparePanel.Children.Add(new TextBlock
        {
            Text = Strings.Get("PlanCompareNodeChanges"),
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Margin = new Thickness(0, 4, 0, 0),
        });
        if (diff.NodeChanges.Count == 0)
        {
            _comparePanel.Children.Add(new TextBlock
            {
                Text = Strings.Get("PlanCompareNoNodeChanges"),
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
            });
            return;
        }

        foreach (var change in diff.NodeChanges)
        {
            _comparePanel.Children.Add(BuildNodeChangeRow(change));
        }
    }

    private static Grid BuildSummaryGrid(IReadOnlyList<PlanFieldChange> summary)
    {
        var grid = new Grid { ColumnSpacing = 16, RowSpacing = 4 };
        for (var i = 0; i < 4; i++)
        {
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        }

        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        AddHeader(grid, 0, Strings.Get("PlanCompareSummaryMetric"));
        AddHeader(grid, 1, Strings.Get("PlanCompareSummaryBaseline"));
        AddHeader(grid, 2, Strings.Get("PlanCompareSummaryCurrent"));
        AddHeader(grid, 3, Strings.Get("PlanCompareSummaryChange"));

        for (var row = 0; row < summary.Count; row++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var change = summary[row];
            AddCell(grid, row + 1, 0, FieldTitle(change.Field), secondary: false);
            AddCell(grid, row + 1, 1, QueryPlanComparison.FormatValue(change.Before, change.Unit), secondary: true);
            AddCell(grid, row + 1, 2, QueryPlanComparison.FormatValue(change.After, change.Unit), secondary: false);
            AddCell(grid, row + 1, 3, QueryPlanComparison.FormatDelta(change) ?? "-", secondary: !change.HasChange);
        }

        return grid;
    }

    private static StackPanel BuildNodeChangeRow(PlanNodeChange change)
    {
        var panel = new StackPanel { Spacing = 2, Margin = new Thickness(0, 4, 0, 4) };
        var (glyph, labelKey) = change.Kind switch
        {
            PlanNodeChangeKind.Added => ("+", "PlanCompareNodeAdded"),
            PlanNodeChangeKind.Removed => ("-", "PlanCompareNodeRemoved"),
            _ => ("~", "PlanCompareNodeChanged"),
        };
        var heading = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6 };
        heading.Children.Add(new TextBlock
        {
            Text = glyph,
            FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
            FontWeight = Microsoft.UI.Text.FontWeights.Bold,
        });
        heading.Children.Add(new TextBlock
        {
            Text = Strings.Get(labelKey),
            Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
            VerticalAlignment = VerticalAlignment.Center,
        });
        heading.Children.Add(new TextBlock
        {
            Text = change.Operation,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        });
        if (change.Relation is { Length: > 0 } relation)
        {
            heading.Children.Add(new TextBlock
            {
                Text = relation,
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
            });
        }

        panel.Children.Add(heading);
        foreach (var field in change.FieldChanges)
        {
            var before = QueryPlanComparison.FormatValue(field.Before, field.Unit);
            var after = QueryPlanComparison.FormatValue(field.After, field.Unit);
            panel.Children.Add(new TextBlock
            {
                Text = Strings.Format("PlanCompareFieldChange", FieldTitle(field.Field), before, after),
                FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
                Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
                TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true,
                Margin = new Thickness(16, 0, 0, 0),
            });
        }

        return panel;
    }

    private void ShowRawDiff(IReadOnlyList<PlanDiffLine> lines, bool truncated)
    {
        _comparePanel.Children.Clear();
        _comparePanel.Children.Add(new InfoBar
        {
            IsOpen = true,
            IsClosable = false,
            Severity = InfoBarSeverity.Informational,
            Message = Strings.Get("PlanCompareRawNotice"),
        });
        var mono = new FontFamily("Cascadia Mono, Consolas, Courier New");
        var text = string.Join('\n', lines.Select(line => (line.Kind switch
        {
            PlanDiffLineKind.Added => "+ ",
            PlanDiffLineKind.Removed => "- ",
            _ => "  ",
        }) + line.Text));
        if (truncated)
        {
            text += "\n" + Strings.Get("PlanCompareRawTruncated");
        }

        _comparePanel.Children.Add(new TextBox
        {
            Text = text,
            IsReadOnly = true,
            AcceptsReturn = true,
            IsSpellCheckEnabled = false,
            TextWrapping = TextWrapping.NoWrap,
            FontFamily = mono,
        });
    }

    private static void AddHeader(Grid grid, int column, string text)
    {
        var block = new TextBlock
        {
            Text = text,
            Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        };
        Grid.SetColumn(block, column);
        grid.Children.Add(block);
    }

    private static void AddCell(Grid grid, int row, int column, string text, bool secondary)
    {
        var block = new TextBlock
        {
            Text = text,
            Style = (Style)Application.Current.Resources[secondary ? "SecondaryTextBlockStyle" : "BodyTextBlockStyle"],
        };
        Grid.SetRow(block, row);
        Grid.SetColumn(block, column);
        grid.Children.Add(block);
    }

    private static string VerdictText(PlanVerdict verdict) => verdict switch
    {
        PlanVerdict.Slower slower => Strings.Format("PlanCompareVerdictSlower", QueryPlanComparison.FormatRatio(slower.Ratio)),
        PlanVerdict.Faster faster => Strings.Format("PlanCompareVerdictFaster", QueryPlanComparison.FormatRatio(faster.Ratio)),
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
