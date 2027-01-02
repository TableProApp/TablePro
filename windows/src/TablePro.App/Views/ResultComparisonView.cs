using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal sealed record ComparisonCandidate(
    Guid Id,
    string Label,
    ResultSet Set,
    IReadOnlyList<ResultColumn> Columns,
    bool Truncated);

// Compares two kept or pinned result sets in ResultsPane, either by chosen key columns or as whole-row multisets.
internal sealed partial class ResultComparisonView : UserControl
{
    private const int MaxDisplayedRows = 2_000;
    private const int MaxReadRows = 50_000;

    private readonly ComboBox _leftPicker = new() { MinWidth = 150 };
    private readonly ComboBox _rightPicker = new() { MinWidth = 150 };
    private readonly DropDownButton _keysButton = new();
    private readonly MenuFlyout _keysMenu = new();
    private readonly CheckBox _diffsOnly = new() { VerticalAlignment = VerticalAlignment.Center };
    private readonly Button _closeButton = new();
    private readonly TextBlock _summary = new() { TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Center };
    private readonly InfoBar _banner = new() { IsClosable = false, IsOpen = false };
    private readonly ProgressRing _ring = new() { Width = 16, Height = 16, IsActive = false, Visibility = Visibility.Collapsed };
    private readonly ListView _rows = new() { SelectionMode = ListViewSelectionMode.None };

    private IReadOnlyList<ComparisonCandidate> _candidates = [];
    private IReadOnlyList<ResultColumnPair> _pairs = [];
    private readonly HashSet<string> _keyNames = new(StringComparer.Ordinal);
    private ResultComparisonResult? _result;
    private SnapshotSource? _leftSnapshot;
    private SnapshotSource? _rightSnapshot;
    private CancellationTokenSource? _running;
    private bool _filling;

    public ResultComparisonView()
    {
        _keysButton.Content = Strings.Get("CompareKeysAll");
        _keysButton.Flyout = _keysMenu;
        _diffsOnly.Content = Strings.Get("CompareDiffsOnly");
        _closeButton.Content = Strings.Get("CompareClose");
        AutomationProperties.SetAutomationId(_leftPicker, "CompareLeftPicker");
        AutomationProperties.SetName(_leftPicker, Strings.Get("CompareLeft"));
        AutomationProperties.SetAutomationId(_rightPicker, "CompareRightPicker");
        AutomationProperties.SetName(_rightPicker, Strings.Get("CompareRight"));
        AutomationProperties.SetAutomationId(_keysButton, "CompareKeyPicker");
        AutomationProperties.SetAutomationId(_diffsOnly, "CompareDiffsOnly");
        AutomationProperties.SetAutomationId(_closeButton, "CompareClose");
        AutomationProperties.SetAutomationId(_rows, "CompareRows");

        _leftPicker.SelectionChanged += (_, _) =>
        {
            if (!_filling)
            {
                _keyNames.Clear();
                UpdateKeyButton();
                QueueCompare();
            }
        };
        _rightPicker.SelectionChanged += (_, _) =>
        {
            if (!_filling)
            {
                _keyNames.Clear();
                UpdateKeyButton();
                QueueCompare();
            }
        };
        _diffsOnly.Checked += (_, _) => RenderRows();
        _diffsOnly.Unchecked += (_, _) => RenderRows();
        _closeButton.Click += (_, _) => CloseRequested?.Invoke(this, EventArgs.Empty);
        _keysMenu.Opening += (_, _) => RebuildKeysMenu();

        var controls = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        controls.Children.Add(_leftPicker);
        controls.Children.Add(new TextBlock { Text = Strings.Get("CompareVs"), VerticalAlignment = VerticalAlignment.Center });
        controls.Children.Add(_rightPicker);
        controls.Children.Add(_keysButton);
        controls.Children.Add(_diffsOnly);
        controls.Children.Add(_ring);

        var header = new Grid { ColumnSpacing = 8, Padding = new Thickness(8, 8, 8, 4) };
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        header.Children.Add(new ScrollViewer
        {
            Content = controls,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
            VerticalScrollBarVisibility = ScrollBarVisibility.Disabled,
        });
        Grid.SetColumn(_closeButton, 1);
        header.Children.Add(_closeButton);

        var info = new StackPanel { Spacing = 4, Padding = new Thickness(8, 0, 8, 4) };
        info.Children.Add(_summary);
        info.Children.Add(_banner);

        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.Children.Add(header);
        Grid.SetRow(info, 1);
        root.Children.Add(info);
        Grid.SetRow(_rows, 2);
        root.Children.Add(_rows);

        Content = root;
    }

    public event EventHandler? CloseRequested;

    public void Show(IReadOnlyList<ComparisonCandidate> candidates, Guid leftId, Guid rightId)
    {
        ArgumentNullException.ThrowIfNull(candidates);
        _candidates = candidates;
        _keyNames.Clear();
        UpdateKeyButton();
        _filling = true;
        try
        {
            _leftPicker.Items.Clear();
            _rightPicker.Items.Clear();
            foreach (var candidate in candidates)
            {
                _leftPicker.Items.Add(candidate.Label);
                _rightPicker.Items.Add(candidate.Label);
            }

            var leftIndex = FindIndex(candidates, leftId);
            var rightIndex = FindIndex(candidates, rightId);
            _leftPicker.SelectedIndex = leftIndex >= 0 ? leftIndex : 0;
            _rightPicker.SelectedIndex = rightIndex >= 0 ? rightIndex : Math.Min(1, candidates.Count - 1);
        }
        finally
        {
            _filling = false;
        }

        QueueCompare();
    }

    public void Clear()
    {
        CancelRunning();
        _candidates = [];
        _pairs = [];
        _result = null;
        _leftSnapshot = null;
        _rightSnapshot = null;
        _rows.Items.Clear();
        _summary.Text = string.Empty;
        _banner.IsOpen = false;
    }

    private void CancelRunning()
    {
        _running?.Cancel();
        _running = null;
        _ring.IsActive = false;
        _ring.Visibility = Visibility.Collapsed;
    }

    private void QueueCompare()
    {
        CancelRunning();
        _rows.Items.Clear();
        _summary.Text = string.Empty;
        _banner.IsOpen = false;
        _result = null;
        _leftSnapshot = null;
        _rightSnapshot = null;

        if (_leftPicker.SelectedIndex < 0 || _leftPicker.SelectedIndex >= _candidates.Count
            || _rightPicker.SelectedIndex < 0 || _rightPicker.SelectedIndex >= _candidates.Count)
        {
            return;
        }

        var left = _candidates[_leftPicker.SelectedIndex];
        var right = _candidates[_rightPicker.SelectedIndex];
        var selectedKeys = new HashSet<string>(_keyNames, StringComparer.Ordinal);
        var cts = new CancellationTokenSource();
        _running = cts;
        _ring.IsActive = true;
        _ring.Visibility = Visibility.Visible;
        _ = RunCompareAsync(left, right, selectedKeys, cts);
    }

    private async Task RunCompareAsync(
        ComparisonCandidate left,
        ComparisonCandidate right,
        HashSet<string> selectedKeys,
        CancellationTokenSource cts)
    {
        try
        {
            var outcome = await Task.Run(() =>
            {
                var leftSnap = SnapshotSource.Read(left.Set, left.Columns, left.Truncated, cts.Token);
                var rightSnap = SnapshotSource.Read(right.Set, right.Columns, right.Truncated, cts.Token);
                var pairs = ResultComparisonEngine.PairColumns(leftSnap.Columns, rightSnap.Columns);
                var keyPairs = pairs
                    .Select((pair, index) => (pair, index))
                    .Where(item => item.pair.IsMatched && selectedKeys.Contains(item.pair.Name))
                    .Select(item => item.index)
                    .ToList();
                var comparison = ResultComparisonEngine.Compare(leftSnap, rightSnap, keyPairs, cts.Token);
                return (leftSnap, rightSnap, pairs, comparison);
            }, cts.Token).ConfigureAwait(true);

            if (!ReferenceEquals(_running, cts) || cts.IsCancellationRequested)
            {
                return;
            }

            _leftSnapshot = outcome.leftSnap;
            _rightSnapshot = outcome.rightSnap;
            _pairs = outcome.pairs;
            _result = outcome.comparison;
            UpdateKeyButton();
            UpdateSummaryAndBanner();
            RenderRows();
        }
        catch (OperationCanceledException)
        {
        }
        catch (DuplicateComparisonKeyException)
        {
            if (ReferenceEquals(_running, cts))
            {
                _banner.Severity = InfoBarSeverity.Error;
                _banner.Message = Strings.Get("CompareDuplicateKey");
                _banner.IsOpen = true;
            }
        }
        catch (ObjectDisposedException)
        {
            if (ReferenceEquals(_running, cts))
            {
                _banner.Severity = InfoBarSeverity.Warning;
                _banner.Message = Strings.Get("CompareResultGone");
                _banner.IsOpen = true;
            }
        }
        catch (TableProException exception)
        {
            if (ReferenceEquals(_running, cts))
            {
                _banner.Severity = InfoBarSeverity.Error;
                _banner.Message = Strings.Error(exception.Error);
                _banner.IsOpen = true;
            }
        }
        finally
        {
            if (ReferenceEquals(_running, cts))
            {
                _running = null;
                _ring.IsActive = false;
                _ring.Visibility = Visibility.Collapsed;
            }

            cts.Dispose();
        }
    }

    private void RebuildKeysMenu()
    {
        _keysMenu.Items.Clear();
        foreach (var pair in _pairs.Where(item => item.IsMatched))
        {
            var item = new ToggleMenuFlyoutItem
            {
                Text = pair.Name,
                IsChecked = _keyNames.Contains(pair.Name),
            };
            item.Click += (_, _) =>
            {
                if (item.IsChecked)
                {
                    _keyNames.Add(pair.Name);
                }
                else
                {
                    _keyNames.Remove(pair.Name);
                }

                UpdateKeyButton();
                QueueCompare();
            };
            _keysMenu.Items.Add(item);
        }

        if (_keysMenu.Items.Count > 0)
        {
            _keysMenu.Items.Add(new MenuFlyoutSeparator());
        }

        var clear = new MenuFlyoutItem { Text = Strings.Get("CompareKeysWholeRow") };
        clear.Click += (_, _) =>
        {
            _keyNames.Clear();
            UpdateKeyButton();
            QueueCompare();
        };
        _keysMenu.Items.Add(clear);
    }

    private void UpdateKeyButton()
    {
        _keysButton.Content = _keyNames.Count == 0
            ? Strings.Get("CompareKeysAll")
            : Strings.Format("CompareKeysSelected", string.Join(", ", _keyNames));
    }

    private void UpdateSummaryAndBanner()
    {
        if (_result is not { } result)
        {
            return;
        }

        var s = result.Summary;
        _summary.Text = string.Join(" · ",
            Strings.Plural("CompareSame", s.Same, s.Same),
            Strings.Plural("CompareChanged", s.Changed, s.Changed),
            Strings.Plural("CompareOnlyLeft", s.OnlyLeft, s.OnlyLeft),
            Strings.Plural("CompareOnlyRight", s.OnlyRight, s.OnlyRight));

        List<string> notes = [];
        if (result.Truncated)
        {
            notes.Add(Strings.Get("CompareTruncated"));
        }

        var unmatched = _pairs.Where(pair => !pair.IsMatched).Select(pair => pair.Name).ToList();
        if (unmatched.Count > 0)
        {
            notes.Add(Strings.Format("CompareUnmatchedColumns", string.Join(", ", unmatched)));
        }

        if (notes.Count > 0)
        {
            _banner.Severity = InfoBarSeverity.Informational;
            _banner.Message = Strings.Sentences([.. notes]);
            _banner.IsOpen = true;
        }
        else
        {
            _banner.IsOpen = false;
        }
    }

    private void RenderRows()
    {
        _rows.Items.Clear();
        if (_result is not { } result || _leftSnapshot is not { } left || _rightSnapshot is not { } right)
        {
            return;
        }

        var diffsOnly = _diffsOnly.IsChecked == true;
        var displayed = 0;
        var mono = new FontFamily("Cascadia Mono, Consolas, Courier New");
        foreach (var row in result.Rows)
        {
            if (diffsOnly && row.Kind == ResultRowDiffKind.Same)
            {
                continue;
            }

            if (displayed >= MaxDisplayedRows)
            {
                _rows.Items.Add(new ListViewItem
                {
                    Content = new TextBlock
                    {
                        Text = Strings.Plural("CompareRowsCapped", MaxDisplayedRows, MaxDisplayedRows),
                        Opacity = 0.75,
                    },
                });
                break;
            }

            displayed++;
            var (glyph, color) = row.Kind switch
            {
                ResultRowDiffKind.Changed => ("~", ThemeColor(changed: true)),
                ResultRowDiffKind.OnlyLeft => ("-", ThemeColor(onlyLeft: true)),
                ResultRowDiffKind.OnlyRight => ("+", ThemeColor(onlyRight: true)),
                _ => ("=", ThemeColor()),
            };

            var line = new Grid { ColumnSpacing = 12, Padding = new Thickness(4, 2, 4, 2) };
            line.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
            line.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(96) });
            line.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var marker = new TextBlock
            {
                Text = glyph,
                FontFamily = mono,
                FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
                Foreground = new SolidColorBrush(color),
            };
            var positions = new TextBlock
            {
                Text = FormatPositions(row),
                FontFamily = mono,
                Opacity = 0.7,
            };
            var detail = new TextBlock
            {
                Text = FormatDetail(row, result.Pairs, left, right),
                FontFamily = mono,
                TextTrimming = TextTrimming.CharacterEllipsis,
            };

            line.Children.Add(marker);
            Grid.SetColumn(positions, 1);
            line.Children.Add(positions);
            Grid.SetColumn(detail, 2);
            line.Children.Add(detail);
            _rows.Items.Add(new ListViewItem { Content = line });
        }
    }

    private Windows.UI.Color ThemeColor(bool changed = false, bool onlyLeft = false, bool onlyRight = false)
    {
        var dark = ActualTheme == ElementTheme.Dark;
        if (changed)
        {
            return dark ? Windows.UI.Color.FromArgb(255, 252, 225, 0) : Windows.UI.Color.FromArgb(255, 157, 93, 0);
        }

        if (onlyLeft)
        {
            return dark ? Windows.UI.Color.FromArgb(255, 255, 153, 164) : Windows.UI.Color.FromArgb(255, 196, 43, 28);
        }

        if (onlyRight)
        {
            return dark ? Windows.UI.Color.FromArgb(255, 108, 203, 95) : Windows.UI.Color.FromArgb(255, 15, 123, 15);
        }

        return dark ? Windows.UI.Color.FromArgb(200, 255, 255, 255) : Windows.UI.Color.FromArgb(160, 0, 0, 0);
    }

    private static string FormatPositions(ResultComparisonRow row)
    {
        var l = row.LeftRow is { } lr ? (lr + 1).ToString(CultureInfo.InvariantCulture) : "-";
        var r = row.RightRow is { } rr ? (rr + 1).ToString(CultureInfo.InvariantCulture) : "-";
        return $"{l} / {r}";
    }

    private static string FormatDetail(
        ResultComparisonRow row,
        IReadOnlyList<ResultColumnPair> pairs,
        SnapshotSource left,
        SnapshotSource right)
    {
        if (row.Kind == ResultRowDiffKind.Changed)
        {
            return string.Join(", ", row.ChangedPairs.Select(index =>
            {
                var pair = pairs[index];
                var lv = left.ReadCell(row.LeftRow!.Value, pair.LeftIndex!.Value).DisplayText;
                var rv = right.ReadCell(row.RightRow!.Value, pair.RightIndex!.Value).DisplayText;
                return $"{pair.Name}: {lv} -> {rv}";
            }));
        }

        var source = row.LeftRow is not null ? left : right;
        var rowIndex = row.LeftRow ?? row.RightRow!.Value;
        var values = pairs
            .Where(pair => (row.LeftRow is not null ? pair.LeftIndex : pair.RightIndex) is not null)
            .Take(6)
            .Select(pair =>
            {
                var col = (row.LeftRow is not null ? pair.LeftIndex : pair.RightIndex)!.Value;
                return $"{pair.Name}={source.ReadCell(rowIndex, col).DisplayText}";
            });
        return string.Join(", ", values);
    }

    private static int FindIndex(IReadOnlyList<ComparisonCandidate> candidates, Guid id)
    {
        for (var index = 0; index < candidates.Count; index++)
        {
            if (candidates[index].Id == id)
            {
                return index;
            }
        }

        return -1;
    }

    private sealed class SnapshotSource : IResultComparisonSource
    {
        private readonly ResultCellToken[][] _rows;

        private SnapshotSource(IReadOnlyList<string> columns, ResultCellToken[][] rows, bool truncated)
        {
            Columns = columns;
            _rows = rows;
            Truncated = truncated;
        }

        public IReadOnlyList<string> Columns { get; }

        public int RowCount => _rows.Length;

        public bool Truncated { get; }

        public ResultCellToken ReadCell(int row, int column) => _rows[row][column];

        public static SnapshotSource Read(
            ResultSet set,
            IReadOnlyList<ResultColumn> columns,
            bool alreadyTruncated,
            CancellationToken cancellationToken)
        {
            var total = set.RowCount;
            var take = (int)Math.Min(total, MaxReadRows);
            var truncated = alreadyTruncated || total > MaxReadRows;
            var colCount = columns.Count;
            var rows = new ResultCellToken[take][];
            using var cursor = set.OpenCursor();
            const int batchSize = 256;
            for (var start = 0; start < take; start += batchSize)
            {
                cancellationToken.ThrowIfCancellationRequested();
                var count = Math.Min(batchSize, take - start);
                var window = cursor.Fetch(start, count, 0, colCount, maxCharacters: 4096, keepLineBreaks: true, dateFormat: GridDateFormat.Iso);
                var fetchedRows = window.RowCount;
                var fetchedCols = Math.Min(colCount, window.ColumnCount);
                for (var r = 0; r < fetchedRows; r++)
                {
                    var cells = new ResultCellToken[colCount];
                    for (var c = 0; c < fetchedCols; c++)
                    {
                        if (window.IsNull(r, c))
                        {
                            cells[c] = ResultCellToken.Null;
                        }
                        else
                        {
                            var text = window.IsTruncated(r, c)
                                ? set.GetCellText(start + r, c) ?? string.Empty
                                : window.GetText(r, c) ?? string.Empty;
                            var kind = window.GetKind(r, c);
                            var mapped = MapKind(kind);
                            // Tag distinct non-scalar kinds so Date, Time, Timestamp, Uuid, etc. never collide.
                            if (mapped == ResultCellKind.Other)
                            {
                                text = $"{kind}:{text}";
                            }

                            cells[c] = new ResultCellToken(mapped, text);
                        }
                    }

                    rows[start + r] = cells;
                }
            }

            return new SnapshotSource([.. columns.Select(column => column.Name)], rows, truncated);
        }

        private static ResultCellKind MapKind(ValueKind kind) => kind switch
        {
            ValueKind.Bool => ResultCellKind.Boolean,
            ValueKind.Integer or ValueKind.UnsignedInteger or ValueKind.WideInteger or ValueKind.Float or ValueKind.Decimal
                => ResultCellKind.Number,
            ValueKind.Bytes => ResultCellKind.Binary,
            ValueKind.Text or ValueKind.Json or ValueKind.Xml => ResultCellKind.Text,
            _ => ResultCellKind.Other,
        };
    }
}
