using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid.Model;
using TablePro.Editor.Model;
using TablePro.Interop;
using Windows.System;
using Windows.UI.Core;

namespace TablePro.App.Views;

// Find in the grid and its highlight rules: both read every row the shown set holds through the core, with the
// pending edits laid over them (core ADR 0094, windows/docs/decisions/0041-grid-find-and-highlight-rules.md).
public sealed partial class ResultsPane
{
    // Typing in the box searches once it settles, as the editor's bar counts again.
    private static readonly TimeSpan FindDelay = TimeSpan.FromMilliseconds(150);

    private readonly GridFindBar _findBar = new();
    private readonly GridSearch _search = new();
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? _findTimer;
    private CancellationTokenSource? _searching;
    // Moves on each change that makes a search under way answer for rows or columns no longer shown.
    private int _findRevision;
    private int _searchingRevision;
    private bool _searchAgain;
    private bool _moveOnAnswer;
    private ResultTints? _tints;
    private IReadOnlyList<HighlightRule> _highlightRules = [];

    // After the rules editor or the cell menu changed the rules, for the tab to keep them.
    public event EventHandler? HighlightRulesChanged;

    public IReadOnlyList<HighlightRule> HighlightRules
    {
        get => _highlightRules;
        set
        {
            ArgumentNullException.ThrowIfNull(value);
            if (HighlightRule.SameRules(_highlightRules, value))
            {
                return;
            }
            _highlightRules = value;
            ApplyHighlights();
        }
    }

    // A grid shows rows to search or colour.
    internal bool CanFind => _picked is not null && ShowsGrid;

    internal bool IsFindOpen => _findBar.IsOpen;

    // The columns the grid can show, never the row locators an engine adds after them.
    internal IReadOnlyList<RuleColumn> RuleColumns =>
        HighlightRuleEditing.ColumnsOf([.. Columns.Select(column => column.Name)]);

    private void InitializeFind()
    {
        Grid.SetRow(_findBar, 1);
        Grid.SetColumn(_findBar, 1);
        ResultsArea.Children.Add(_findBar);
        _findBar.QueryChanged += (_, _) => QueueSearch(moving: true, invalidates: true);
        _findBar.NextRequested += (_, back) => StepFind(!back);
        _findBar.CloseRequested += (_, _) => CloseFind(refocus: true);
        ResultGrid.KeyDown += OnGridFindKeyDown;
        // A match is the text the grid shows, so dates laid out another way are searched again.
        ResultGrid.DateFormatChanged += (_, _) =>
        {
            if (_findBar.IsOpen && _findBar.Query.Length > 0)
            {
                QueueSearch(moving: false, invalidates: true);
            }
        };
    }

    // Ctrl+F, or the keys a preset gave Find, with the grid focused; Edit > Find while the grid had focus last.
    internal void OpenFind()
    {
        if (!CanFind)
        {
            return;
        }
        if (!_findBar.IsOpen)
        {
            _search.Start(FocusedCell());
        }
        _findBar.Open();
        if (_findBar.Query.Length > 0 && _search.Matches is null)
        {
            QueueSearch(moving: true, invalidates: true);
        }
    }

    internal void CloseFind(bool refocus)
    {
        if (!_findBar.IsOpen)
        {
            return;
        }
        _findBar.Close();
        _findTimer?.Stop();
        _searching?.Cancel();
        _moveOnAnswer = false;
        _searchAgain = false;
        _findRevision++;
        var cursor = _search.Cursor;
        _search.Clear();
        _tints?.SetFind(null, null);
        ResultGrid.TintsChanged();
        if (!refocus)
        {
            return;
        }
        if (cursor is { } cell && DisplayColumn(cell.Column) is var column and >= 0 && cell.Row < ResultGrid.RowCount)
        {
            ResultGrid.SelectCell((int)cell.Row, column, extend: false);
        }
        ResultGrid.Focus(FocusState.Keyboard);
    }

    // A set came to the grid: its tints start over, and an open find searches it.
    private void ShowTints(ResultSet set)
    {
        ResultGrid.Tints = null;
        _tints?.Dispose();
        _tints = ResultGrid.Data is { } data ? new ResultTints(data) : null;
        if (_tints is { } tints)
        {
            tints.SetHighlighter(_highlightRules.Count == 0 ? null : set.Highlighter(_highlightRules));
            tints.BlocksRead += (_, _) =>
            {
                if (ReferenceEquals(tints, _tints))
                {
                    ResultGrid.TintsChanged();
                }
            };
        }
        ResultGrid.Tints = _tints;
        _search.Clear();
        _findBar.Show(_search.Status);
        if (_findBar.IsOpen && _findBar.Query.Length > 0)
        {
            QueueSearch(moving: false, invalidates: true);
        }
    }

    private void DropTints()
    {
        _findTimer?.Stop();
        _searching?.Cancel();
        ResultGrid.Tints = null;
        _tints?.Dispose();
        _tints = null;
        _search.Clear();
        CloseFind(refocus: false);
    }

    // Rows arrived, the edits moved or the columns were arranged again: the colors and the matches read them anew.
    // Arriving rows leave the matches found so far where they are; an edit or a new column order moves them.
    internal void TintedRowsChanged(bool rowsArrived = false)
    {
        // Rows on screen keep their colors as more arrive, so only an edit draws them again.
        if (_tints is { IsActive: true } tints)
        {
            if (rowsArrived)
            {
                tints.RowsArrived();
            }
            else
            {
                tints.Refresh();
                ResultGrid.TintsChanged();
            }
        }
        if (_findBar.IsOpen && _findBar.Query.Length > 0)
        {
            QueueSearch(moving: false, invalidates: !rowsArrived);
        }
    }

    private void ApplyHighlights()
    {
        if (_tints is null || ShownSet is not { } set)
        {
            return;
        }
        _tints.SetHighlighter(_highlightRules.Count == 0 ? null : set.Highlighter(_highlightRules));
        ResultGrid.TintsChanged();
    }

    // The editor and the cell menu change the rules here, so the grid shows them at once and the tab keeps them.
    internal void ChangeHighlightRules(IReadOnlyList<HighlightRule> rules)
    {
        ArgumentNullException.ThrowIfNull(rules);
        if (HighlightRule.SameRules(_highlightRules, rules))
        {
            return;
        }
        HighlightRules = rules;
        HighlightRulesChanged?.Invoke(this, EventArgs.Empty);
    }

    internal async Task EditHighlightRulesAsync()
    {
        if (!CanFind)
        {
            return;
        }
        await HighlightRulesDialog.ShowAsync(this, RuleColumns, _highlightRules, ChangeHighlightRules)
            .ConfigureAwait(true);
    }

    // The cell menu's Highlight: a row or cell rule on the focused cell's value in a color, as macOS offers it.
    internal MenuFlyoutSubItem HighlightMenu()
    {
        var menu = new MenuFlyoutSubItem { Text = Strings.Get("GridMenuHighlight") };
        menu.Items.Add(GridMenus.Item("GridMenuHighlightRules", CanFind, async () => await EditHighlightRulesAsync()
            .ConfigureAwait(true)));
        var columns = RuleColumns;
        var column = DataColumn(ResultGrid.FocusedColumn);
        var value = CanViewValue && column < columns.Count && ResultGrid.Data is { } data
            ? CellValue.Read(data, ShownSet, ResultGrid.FocusedRow, ResultGrid.FocusedColumn, 1_000, 1)
            : null;
        if (value is null || column < 0 || column >= columns.Count)
        {
            return menu;
        }
        var start = HighlightRule.New(columns[column].Name);
        var existing = new List<HighlightRule>();
        var sections = new List<MenuFlyoutItemBase>();
        foreach (var target in new[] { HighlightTarget.Row, HighlightTarget.Cell })
        {
            if (HighlightRuleEditing.QuickRule(start, columns[column], value, target, HighlightColor.Yellow) is not { } quick)
            {
                continue;
            }
            var kept = _highlightRules.FirstOrDefault(rule => HighlightRuleEditing.SameCondition(rule, quick));
            if (kept is not null)
            {
                existing.Add(kept);
            }
            var colors = new MenuFlyoutSubItem { Text = HighlightRulesDialog.QuickTitle(quick) };
            foreach (var color in HighlightRuleEditing.Colors)
            {
                var item = new RadioMenuFlyoutItem
                {
                    Text = HighlightRulesDialog.ColorName(color),
                    GroupName = "HighlightColor" + target,
                    IsChecked = kept is { Enabled: true } && kept.Color == color,
                    Icon = HighlightRulesDialog.Swatch(color),
                };
                var rule = (kept ?? quick) with { Color = color, Enabled = true };
                item.Click += (_, _) => ChangeHighlightRules(HighlightRuleEditing.ApplyQuick(_highlightRules, rule));
                colors.Items.Add(item);
            }
            sections.Add(colors);
        }
        if (sections.Count == 0)
        {
            return menu;
        }
        menu.Items.Insert(0, new MenuFlyoutSeparator());
        for (var index = sections.Count - 1; index >= 0; index--)
        {
            menu.Items.Insert(0, sections[index]);
        }
        if (existing.Count > 0)
        {
            menu.Items.Insert(sections.Count, GridMenus.Item("GridMenuRemoveHighlight", true, () =>
                ChangeHighlightRules(existing.Aggregate(_highlightRules, HighlightRuleEditing.RemoveSameCondition))));
        }
        return menu;
    }

    private FoundCell? FocusedCell() =>
        ResultGrid.RowCount > 0 && ResultGrid.ColumnCount > 0
            ? new FoundCell(ResultGrid.FocusedRow, DataColumn(ResultGrid.FocusedColumn))
            : null;

    // Typing restarts the wait so the box settles first; rows arriving keep the wait under way, so a stream of them
    // never holds a search off.
    private void QueueSearch(bool moving, bool invalidates)
    {
        _moveOnAnswer |= moving;
        if (invalidates)
        {
            _findRevision++;
            _searching?.Cancel();
        }
        if (_findTimer is null)
        {
            _findTimer = DispatcherQueue.CreateTimer();
            _findTimer.Interval = FindDelay;
            _findTimer.IsRepeating = false;
            _findTimer.Tick += async (_, _) => await SearchAsync().ConfigureAwait(true);
        }
        if (moving || invalidates || !_findTimer.IsRunning)
        {
            _findTimer.Stop();
            _findTimer.Start();
        }
    }

    private async Task SearchAsync()
    {
        // A search of the same rows and columns still under way answers first, and this one follows it.
        if (_searching is not null && _searchingRevision == _findRevision)
        {
            _searchAgain = true;
            return;
        }
        _searching?.Cancel();
        _searchAgain = false;
        var query = _findBar.Query;
        var set = ShownSet;
        var tints = _tints;
        if (!_findBar.IsOpen || query.Length == 0 || set is null || tints is null)
        {
            _moveOnAnswer = false;
            _search.Clear();
            tints?.SetFind(null, null);
            ResultGrid.TintsChanged();
            _findBar.Show(_search.Status);
            return;
        }
        var revision = _findRevision;
        using var searching = new CancellationTokenSource();
        _searching = searching;
        _searchingRevision = revision;
        GridFind found;
        try
        {
            found = await set.FindAsync(
                    query, tints.ShownColumns(), tints.Overlay(), ResultGrid.DateFormat, searching.Token)
                .ConfigureAwait(true);
        }
        catch (OperationCanceledException)
        {
            return;
        }
        catch (TableProException)
        {
            return;
        }
        // The set was let go while the search ran, as when the tab closed.
        catch (ObjectDisposedException)
        {
            return;
        }
        finally
        {
            if (ReferenceEquals(_searching, searching))
            {
                _searching = null;
            }
        }
        // An edit, a new column order, a newer query, a closed bar or another set took this one's place.
        if (searching.IsCancellationRequested || revision != _findRevision || !_findBar.IsOpen
            || !ReferenceEquals(tints, _tints) || !string.Equals(query, _findBar.Query, StringComparison.Ordinal))
        {
            found.Dispose();
            return;
        }
        // A typed search's move waits for the answer that lands, whichever search a later change started.
        var target = _search.Take(new CoreMatches(found), _moveOnAnswer);
        _moveOnAnswer = false;
        tints.SetFind(found, _search.CurrentCell);
        ResultGrid.TintsChanged();
        if (target is { } cell)
        {
            Visit(cell);
        }
        _findBar.Show(_search.Status);
        if (_searchAgain)
        {
            _searchAgain = false;
            QueueSearch(moving: false, invalidates: false);
        }
    }

    private void StepFind(bool forward)
    {
        if (_search.Matches is null)
        {
            if (_findBar.Query.Length > 0)
            {
                QueueSearch(moving: true, invalidates: true);
            }
            return;
        }
        if (_search.Step(forward) is { } cell)
        {
            _tints?.SetCurrent(cell);
            ResultGrid.TintsChanged();
            Visit(cell);
        }
        _findBar.Show(_search.Status);
    }

    // Selects the match's cell and scrolls to it, leaving the keyboard in the box.
    private void Visit(FoundCell cell)
    {
        var column = DisplayColumn(cell.Column);
        if (column >= 0 && cell.Row < ResultGrid.RowCount)
        {
            ResultGrid.SelectCell((int)cell.Row, column, extend: false);
        }
    }

    private void OnGridFindKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Handled || ResultGrid.IsEditing)
        {
            return;
        }
        var control = Down(VirtualKey.Control);
        var alt = Down(VirtualKey.Menu);
        var shift = Down(VirtualKey.Shift);
        if (DisplaySettings.Keymap.KeysOf("find").Any(chord => EditorKey.VirtualKeyOf(chord.Key) == (int)e.Key
            && chord.Control == control && chord.Alt == alt && chord.Shift == shift))
        {
            OpenFind();
            e.Handled = CanFind;
        }
        else if (_findBar.IsOpen && e.Key == VirtualKey.F3 && !control && !alt)
        {
            StepFind(!shift);
            e.Handled = true;
        }
        else if (_findBar.IsOpen && e.Key == VirtualKey.Escape)
        {
            CloseFind(refocus: true);
            e.Handled = true;
        }
    }

    private static bool Down(VirtualKey key) =>
        InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(CoreVirtualKeyStates.Down);
}
