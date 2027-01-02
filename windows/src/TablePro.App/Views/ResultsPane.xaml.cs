using System.Globalization;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.DataGrid.Model;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// A sort of the rows held shows a sorted copy, so the run's own sets keep arrival order for the next sort.
public sealed partial class ResultsPane : UserControl, IResultsView
{
    private readonly RunMessages _messages = new(Strings.Get("MessagesCutShort"));
    private List<HeldSet> _held = [];
    private HeldSet? _picked;

    // A set the limit dropped while the grid showed it, kept in _held and the picker until the run lets it go.
    private HeldSet? _leaving;
    private int _droppedSets;
    private ResultSet? _sorted;
    private ResultSet? _shown;
    private long? _milliseconds;
    private bool _picking;
    private ResultsView _view;
    private ResultsView? _pickedView;
    private bool _messagesQueued;
    private GridSort _sort = GridSort.None;
    private CancellationTokenSource? _summing;
    private Action? _tryAgain;
    private Action? _goToError;
    private bool _offersFileAccess;
    private Action? _fix;
    private SelectionSummary? _summary;
    private readonly JsonResultView _jsonView = new() { Visibility = Visibility.Collapsed };
    private bool _showsJson;
    private CancellationTokenSource? _jsonWrite;
    private bool _jsonStale;
    private readonly QueryPlanView _planView = new() { Visibility = Visibility.Collapsed };
    private bool _showsPlan;
    private readonly ResultComparisonView _comparisonView = new() { Visibility = Visibility.Collapsed };
    private bool _showsComparison;
    private const long PinnedSpillBudgetBytes = 16 * 1024 * 1024;
    private readonly RunWait _wait = new(TimeProvider.System);
    private readonly DispatcherQueueTimer _waitTimer;

    // The Run All the list shows, and whose sets a picked line reads; null outside a script's results.
    private ITabScriptRun? _scriptRun;
    private ScriptLog? _log;
    private bool _listing;

    private static readonly TimeSpan SummaryDelay = TimeSpan.FromMilliseconds(150);

    // Rows that arrive together, or edits made in a row, are written once.
    private static readonly TimeSpan JsonDelay = TimeSpan.FromMilliseconds(100);

    public ResultsPane()
    {
        InitializeComponent();
        InitializeFind();
        Grid.SetRow(_jsonView, 2);
        Grid.SetColumn(_jsonView, 1);
        ResultsArea.Children.Add(_jsonView);
        Grid.SetRow(_planView, 2);
        Grid.SetColumn(_planView, 1);
        ResultsArea.Children.Add(_planView);
        Grid.SetRow(_comparisonView, 2);
        Grid.SetColumn(_comparisonView, 1);
        _comparisonView.CloseRequested += (_, _) => CloseComparison();
        ResultsArea.Children.Add(_comparisonView);
        Placeholder.Text = Strings.Get("ResultsEmpty");
        ResultGrid.SizeColumnsToContent = true;
        ResultGrid.ShowsCellTips = true;
        ResultGrid.SortRequested += (_, sort) =>
        {
            _sort = ToData(sort);
            SortRequested?.Invoke(this, _sort);
        };
        ResultGrid.FocusedCellChanged += (_, _) => QueueSummary();
        ResultGrid.CopyStopped += (_, _) => Status(Strings.Get("GridCopyChanged"));
        ResultGrid.SelectedCellsChanged += (_, _) => QueueSummary();
        DisplaySettings.Follow(ResultGrid);
        _waitTimer = DispatcherQueue.CreateTimer();
        _waitTimer.IsRepeating = false;
        _wait.Changed += (_, _) => FollowWait();
        // A tab out of view keeps no timer, and finds its run's wait again when it comes back.
        Loaded += (_, _) => FollowWait();
        Unloaded += (_, _) => FollowWait();
    }

    public event EventHandler<string>? StatusChanged;

    // The grid already shows the new sort; the tab runs it, or sets Sort back.
    public event EventHandler<GridSort>? SortRequested;

    // The grid shows another set of the run, unsorted.
    public event EventHandler? ResultPicked;

    public event EventHandler? ShownSetChanged;

    internal event EventHandler? FileAccessRequested;

    public DataGridView GridView => ResultGrid;

    // The tab's own choice, not a setting: DisplaySettings would push one value into every open tab.
    public bool WrapsText
    {
        get => ResultGrid.WrapsText;
        set => ResultGrid.WrapsText = value;
    }

    public TextBox MessagesBox => MessagesText;

    internal TextBox JsonTextBox => _jsonView.TextBox;

    // The text the Edit menu's Copy and Select All reach once text had focus: the messages or the JSON, whichever shows.
    internal TextBox? ShownText =>
        MessagesText.Visibility == Visibility.Visible ? MessagesText
        : _showsPlan ? _planView.ShownText
        : _jsonView.ShowsText ? _jsonView.TextBox
        : null;

    // JSON and the plan hide the grid, so Copy and Select All must not reach its selection.
    internal bool ShowsGrid => ResultGrid.Visibility == Visibility.Visible;

    // What shows: the grid, or the messages, the JSON or the plan in its place.
    internal void FocusContent()
    {
        if (ShownText is { } text)
        {
            text.Focus(FocusState.Programmatic);
        }
        else if (ShowsGrid)
        {
            ResultGrid.Focus(FocusState.Programmatic);
        }
    }

    // The columns of the set the grid shows.
    public IReadOnlyList<ResultColumn> Columns { get; private set; } = [];

    // Only a run with one result set can be sorted by running its statement again.
    public int ResultSetCount { get; private set; }

    public long RowCount { get; private set; }

    // A table tab words its own page of rows from the count, the milliseconds and whether the limit cut it.
    internal Func<long, long, bool, string>? RowsStatus { get; set; }

    // A table tab lays its edits over each set, so the grid gets them without being given its data again.
    internal bool ShowsEdits { get; set; }

    // Query tabs opt in to keeping, pinning, closing, and comparing result sets across runs.
    internal bool SupportsResultTabs { get; set; }

    internal bool IsShowingEarlierResult => _picked is { FromCurrentRun: false };

    public TransactionState Transaction { get; private set; } = TransactionState.Idle;

    public QueryOutcome? Outcome { get; private set; }

    public long? RowsAffected { get; private set; }

    // In the set's own columns, kept here since a hidden column's sort still orders the rows; the grid shows it on the
    // column where the table tab's layout put it.
    public GridSort Sort
    {
        get => _sort;
        set
        {
            _sort = value;
            ResultGrid.Sort = ToDisplay(value);
        }
    }

    // A table tab's own order for the columns of each set it shows: the shown ones and how many are frozen.
    internal Func<IReadOnlyList<ResultColumn>, ArrangedColumns>? Arrangement { get; set; }

    // The grid's column at a display position, as the set numbers it.
    internal int DataColumn(int column) =>
        ResultGrid.Data is EditedGridData edited && column >= 0 && column < edited.ColumnCount
            ? edited.DataColumn(column)
            : column;

    // Where the grid shows a column of the set; -1 for one the layout hides.
    internal int DisplayColumn(int column) =>
        ResultGrid.Data is EditedGridData edited ? edited.DisplayColumn(column) : column;

    // The layout changed: the grid takes the new order and keeps the rows, the widths and the sort it shows.
    internal void Rearrange()
    {
        if (ResultGrid.Data is not EditedGridData edited || Arrangement is not { } arrange)
        {
            return;
        }

        var arranged = arrange(Columns);
        var before = edited.ColumnOrder.ToList();
        if (!before.SequenceEqual(arranged.Order))
        {
            edited.Arrange(arranged.Order);
            ResultGrid.RearrangeColumns([.. arranged.Order.Select(column => before.IndexOf(column))]);
        }

        ResultGrid.FrozenColumnCount = arranged.Frozen;
        ResultGrid.Sort = ToDisplay(_sort);
        QueueSummary();
        QueueJson();
        TintedRowsChanged();
    }

    private GridSort ToData(GridSort sort) =>
        sort.Column >= 0 && ResultGrid.Data is EditedGridData edited && sort.Column < edited.ColumnCount
            ? sort with { Column = edited.DataColumn(sort.Column) }
            : sort;

    // A sort on a hidden column still orders the rows; only its header mark has nowhere to show.
    private GridSort ToDisplay(GridSort sort) =>
        sort.Column >= 0 && ResultGrid.Data is EditedGridData edited
            ? edited.DisplayColumn(sort.Column) is var column and >= 0 ? sort with { Column = column } : GridSort.None
            : sort;

    public ResultSet? ShownSet => _sorted ?? _picked?.Set;

    public long? SizeLimit => _picked?.Result.SizeLimit;

    public long ShownRowCount => ShownSet?.RowCount ?? 0;

    internal bool CanViewValue =>
        ResultGrid.Data is { RowCount: > 0, ColumnCount: > 0 } data
        && ResultGrid.FocusedRow < data.RowCount && ResultGrid.FocusedColumn < data.ColumnCount;

    // The edits laid over the rows shown, whose binary values the grid holds only the start of.
    internal Func<TableEdits?>? PendingEdits { get; set; }

    // Puts a file's bytes in the cell at a row and a column of the set; null where the cell takes none.
    internal Func<int, int, Func<ReadOnlyMemory<byte>, CellLoad>?>? LoadBytes { get; set; }

    // The focused cell's whole value, with its pending edit where a table tab holds one.
    internal async Task ViewValueAsync()
    {
        if (!CanViewValue || ResultGrid.Data is not { } data)
        {
            return;
        }

        var row = ResultGrid.FocusedRow;
        var displayColumn = ResultGrid.FocusedColumn;
        var source = data is EditedGridData edited ? edited.DataColumn(displayColumn) : displayColumn;
        var shown = ShownSet;
        CellValue? value;
        try
        {
            value = CellValue.Read(data, shown, row, displayColumn, pendingBytes: PendingBytesAt(row, source));
        }
        catch (TableProException exception)
        {
            ShowError(exception.Error);
            return;
        }

        if (value is not null)
        {
            bool IsCurrent() => ReferenceEquals(shown, ShownSet);

            // A value can be larger than the viewer shows, so the pool reads it once a file is picked for it.
            async Task<ReadOnlyMemory<byte>?> ReadWholeAsync()
            {
                var read = PendingEdits?.Invoke()?.ReadBytes(row, source);
                if (!IsCurrent() || (read is null && (shown is null || row >= shown.RowCount)))
                {
                    return null;
                }

                try
                {
                    return (await Task.Run(read ?? (() => shown!.GetCellBytes(row, source, value.ByteLength)))
                        .ConfigureAwait(true))?.Bytes;
                }
                catch (Exception error) when (error is TableProException or ObjectDisposedException)
                {
                    return null;
                }
            }

            // The rows can be read again while the file picker is open, and the place then names another row.
            var load = LoadBytes?.Invoke(row, source);
            Func<ReadOnlyMemory<byte>, CellLoad>? loadCurrent = load is null
                ? null
                : bytes => IsCurrent() ? load(bytes) : new CellLoad.Refused(Strings.Get("ValueViewerRowsChanged"));
            await CellValueViewer.ShowAsync(this, value, ReadWholeAsync, loadCurrent).ConfigureAwait(true);
        }
    }

    private Func<long, CellBytes?> PendingBytesAt(int row, int column) =>
        maxBytes => PendingEdits?.Invoke()?.GetBytes(row, column, maxBytes);

    // The focused cell as far as a filter by its value reads it: NULL or binary, and its text up to the longest a
    // filter takes. Null when there is no cell or it cannot be read.
    internal CellValue? FocusedCellForFilter()
    {
        if (!CanViewValue || ResultGrid.Data is not { } data)
        {
            return null;
        }

        try
        {
            var (row, column) = (ResultGrid.FocusedRow, ResultGrid.FocusedColumn);
            return CellValue.Read(
                data,
                ShownSet,
                row,
                column,
                CellFilters.MaximumValueLength,
                1,
                PendingBytesAt(row, data is EditedGridData edited ? edited.DataColumn(column) : column));
        }
        catch (TableProException)
        {
            return null;
        }
    }

    // About the rows, not a failure of the run, so the status keeps what the run said.
    internal void ShowNotice(string message)
    {
        ClearErrorActions();
        ErrorBar.Severity = InfoBarSeverity.Informational;
        ErrorBar.Message = message;
        ErrorBar.IsOpen = false;
        ErrorBar.IsOpen = true;
    }

    public async Task<bool> SortHeldRowsAsync(GridSort sort, CancellationToken cancellationToken)
    {
        var picked = _picked;
        if (picked is null || sort.Column < 0 || sort.Column >= Columns.Count)
        {
            return false;
        }

        var sorted = await picked.Set
            .SortedAsync(sort.Column, sort.Direction == SortDirection.Ascending, cancellationToken)
            .ConfigureAwait(true);
        if (!ReferenceEquals(picked, _picked))
        {
            sorted.Dispose();
            return false;
        }

        var previous = _sorted;
        _sorted = sorted;
        ShowData(sorted, Columns, sort);
        previous?.Dispose();
        ShownMayHaveChanged();
        return true;
    }

    public void ShowError(CoreError failure)
    {
        ShowError(Strings.Error(failure));
        OfferFileAccess(failure);
    }

    // Fix with AI on the error bar while a refused run's error shows; null takes it away.
    internal void OfferFix(Action? fix)
    {
        _fix = fix;
        ShowErrorActions();
    }

    public void ShowError(string message)
    {
        ClearErrorActions();
        ErrorBar.Severity = InfoBarSeverity.Error;
        ErrorBar.Message = message;
        ErrorBar.IsOpen = false;
        ErrorBar.IsOpen = true;
        Status(Strings.Get("StatusRunFailed"));
    }

    // Only for a read of rows: a statement that failed may still have run, so its bar never offers to run it again.
    internal void OfferTryAgain(Action tryAgain)
    {
        _tryAgain = tryAgain;
        ShowErrorActions();
    }

    // On the failed run's bar, which every later message replaces along with its buttons.
    internal void OfferGoToError(Action go)
    {
        _goToError = go;
        ShowErrorActions();
    }

    private void OfferFileAccess(CoreError failure)
    {
        _offersFileAccess = FileAccessRefusal.Is(failure);
        ShowErrorActions();
    }

    private void ClearErrorActions()
    {
        _tryAgain = null;
        _goToError = null;
        _fix = null;
        _offersFileAccess = false;
        ShowErrorActions();
    }

    // One action is the bar's own button; more sit side by side under the message, as the Linux app shows them.
    private void ShowErrorActions()
    {
        var buttons = new List<Button>(4);
        if (_tryAgain is { } tryAgain)
        {
            buttons.Add(ErrorAction("ResultsTryAgain", "ResultsTryAgainButton", tryAgain));
        }

        if (_offersFileAccess)
        {
            buttons.Add(ErrorAction(
                "AllowFileAccess", "AllowFileAccessButton", () => FileAccessRequested?.Invoke(this, EventArgs.Empty)));
        }

        if (_goToError is { } go)
        {
            buttons.Add(ErrorAction("GoToError", "GoToErrorButton", go));
        }

        if (_fix is { } fix)
        {
            buttons.Add(ErrorAction("AiFix", "FixWithAiButton", fix));
        }

        ErrorBar.ActionButton = buttons.Count == 1 ? buttons[0] : null;
        if (buttons.Count < 2)
        {
            ErrorBar.Content = null;
            return;
        }

        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Margin = new Thickness(0, 0, 0, 12) };
        foreach (var button in buttons)
        {
            row.Children.Add(button);
        }

        ErrorBar.Content = row;
    }

    private static Button ErrorAction(string text, string automationId, Action act)
    {
        var button = new Button { Content = Strings.Get(text) };
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += (_, _) => act();
        return button;
    }

    private void FollowWait()
    {
        _waitTimer.Stop();
        // The timer holds its handler, and through it a closed tab's pane.
        _waitTimer.Tick -= OnWaitOver;
        // Read once: a second look could pass the delay, with the bar still hidden and no timer to show it.
        var left = _wait.Left;
        var shows = left == TimeSpan.Zero;
        RunProgress.IsIndeterminate = shows;
        RunProgress.Visibility = shows ? Visibility.Visible : Visibility.Collapsed;
        if (IsLoaded && !shows && left is { } wait)
        {
            _waitTimer.Interval = wait;
            _waitTimer.Tick += OnWaitOver;
            _waitTimer.Start();
        }
    }

    private void OnWaitOver(DispatcherQueueTimer sender, object args) => FollowWait();

    // A run that ended with nothing to show and nothing to say of it, as one cancelled or lost, leaves no "Running...".
    private void SettlePlaceholder()
    {
        if (string.Equals(Placeholder.Text, Strings.Get("StatusRunning"), StringComparison.Ordinal))
        {
            Placeholder.Text = Strings.Get("ResultsEmpty");
        }
    }

    public void Clear()
    {
        _wait.End();
        ClearPlan();
        LeaveScript();
        Release();
        Outcome = null;
        RowsAffected = null;
        ClearErrorActions();
        ErrorBar.IsOpen = false;
        Placeholder.Text = Strings.Get("ResultsEmpty");
        _messages.Reset();
        ShowMessages();
        SelectView(ResultsView.Results);
    }

    // The plan the tab's Explain command built, shown over the results area with its own Tree, Raw and Compare modes. A null
    // plan means the output did not parse, so only its raw text shows.
    internal void ShowPlan(QueryPlan? plan, QueryPlanContext context, DatabaseSession session)
    {
        CloseFind(refocus: false);
        ClearErrorActions();
        ErrorBar.IsOpen = false;
        LeaveScript();
        Release();
        _showsPlan = true;
        _planView.Show(plan, context, session);
        ViewBar.Visibility = Visibility.Collapsed;
        ResultsArea.Visibility = Visibility.Visible;
        ShowResultViews();
        Status(Strings.Get(plan is null ? "PlanRawOnly" : "PlanReady"));
    }

    private void ClearPlan()
    {
        if (!_showsPlan)
        {
            return;
        }

        _showsPlan = false;
        _planView.Clear();
        _planView.Visibility = Visibility.Collapsed;
    }

    // The sets shown stay until the new run's first set has rows or ends, so a sort or a refresh never blanks the grid.
    public async Task ShowRunAsync(ITabRun run, GridSort sort, int visibleColumns, int keptSets,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(run);
        ClearPlan();
        ClearComparison();
        LeaveScript();
        ClearErrorActions();
        ErrorBar.IsOpen = false;
        Status(Strings.Get("StatusRunning"));
        ResultSetCount = 0;
        _droppedSets = 0;
        Outcome = null;
        RowsAffected = null;
        _milliseconds = null;
        using var waiting = _wait.Begin();
        if (_picked is null)
        {
            Placeholder.Text = Strings.Get("StatusRunning");
            ShowResultViews();
        }

        // The last run's messages stay on screen until this one's arrive or it ends, as its rows do.
        _messages.Reset();
        _pickedView = null;
        var results = new RunResults(Strings.Get("ResultSetItem"), Strings.Get("ResultSetItemMore"), keptSets);
        var incoming = new List<HeldSet>();
        var heldBy = new Dictionary<RunResult, HeldSet>();
        var adopted = false;
        long? affected = null;
        // Only the counts a statement reported, so a run where none did keeps none.
        long? counted = null;
        void Adopt()
        {
            if (adopted || incoming.Count == 0)
            {
                return;
            }

            adopted = true;
            ShowRun(incoming, sort);
            if (_pickedView is null)
            {
                SelectView(ResultsView.Results);
            }
        }

        try
        {
            await foreach (var queryEvent in run.ReadEventsAsync(cancellationToken).ConfigureAwait(true))
            {
                switch (queryEvent)
                {
                    case QueryEvent.ResultSetStarted started:
                        ResultSetCount++;
                        if (run.GetResultSet(started.SetIndex) is { } set)
                        {
                            var result = results.Add(
                                started.SetIndex, started.Columns.Take(visibleColumns).ToList(), out var dropped);
                            var label = results.Label(result);
                            var item = new ComboBoxItem { Content = label };
                            var held = new HeldSet(result, set, item, label);
                            incoming.Add(held);
                            heldBy.Add(result, held);
                            if (ReferenceEquals(_held, incoming))
                            {
                                ListInPicker(item);
                            }

                            LetGoOfLeaving();
                            if (dropped is not null && heldBy.Remove(dropped, out var gone))
                            {
                                run.ReleaseSet(gone.Result.SetIndex);
                                DropSet(incoming, gone);
                            }
                        }

                        break;
                    case QueryEvent.RowsAppended
                        or QueryEvent.RowLimitReached
                        or QueryEvent.ByteLimitReached
                        or QueryEvent.ResultSetFinished:
                        if (results.Apply(queryEvent) is { } changed
                            && heldBy.GetValueOrDefault(changed) is { } grown)
                        {
                            var label = results.Label(changed);
                            grown.BaseLabel = label;
                            if (grown.Item is { } item)
                            {
                                item.Content = grown.DisplayLabel();
                            }

                            if (queryEvent is QueryEvent.RowsAppended or QueryEvent.ResultSetFinished)
                            {
                                RowsArrived(grown, ended: queryEvent is QueryEvent.ResultSetFinished);
                            }
                        }

                        break;
                    case QueryEvent.CommandCompleted command:
                        affected = (affected ?? 0) + (command.RowsAffected ?? 0);
                        if (command.RowsAffected is { } rows)
                        {
                            counted = (counted ?? 0) + rows;
                        }

                        break;
                    case QueryEvent.Notice or QueryEvent.NoticeLimitReached:
                        _messages.Add(queryEvent);
                        QueueMessages();
                        break;
                    // A column's type named late changes how a rule compares it, as a number or as text.
                    case QueryEvent.ColumnsResolved when ReferenceEquals(_held, incoming):
                        TintedRowsChanged();
                        break;
                    case QueryEvent.Finished finished:
                        Adopt();
                        _wait.End();
                        ShowAtEnd(results, heldBy);
                        LetGoOfLeaving();
                        _droppedSets = results.Dropped;
                        RowCount = adopted ? (_picked?.Result.Rows ?? 0) : 0;
                        Transaction = finished.Transaction;
                        Outcome = finished.Outcome;
                        RowsAffected = counted;
                        Finish(finished.Outcome, adopted, affected);
                        ShowMessages();
                        SelectView(_messages.ViewAtEnd(adopted, _pickedView));
                        break;
                    default:
                        break;
                }
            }
        }
        finally
        {
            // A run read no further, as when its tab closed, never shows the sets it held back.
            if (!adopted)
            {
                DisposeSets(incoming, null);
            }

            SettlePlaceholder();
        }

        void RowsArrived(HeldSet held, bool ended)
        {
            if (ReferenceEquals(held, incoming[0]))
            {
                Adopt();
            }

            if (ReferenceEquals(held, _picked))
            {
                ResultGrid.RowsChanged();
                TintedRowsChanged(rowsArrived: true);
                QueueJson(rowsArrived: true);
                if (ended)
                {
                    ShowPickedLabel();
                }
            }
        }
    }

    public GridPlace Place => ResultGrid.Place;

    public void ShowInPlace(PageRows page, GridPlace place)
    {
        ArgumentNullException.ThrowIfNull(page);
        ArgumentNullException.ThrowIfNull(place);
        if (page.Set is not { } set)
        {
            return;
        }

        var (previous, sorted) = (_held, _sorted);
        var held = new HeldSet(page.Result, set, null);
        _held = [held];
        _picked = held;
        _leaving = null;
        _sorted = null;
        Columns = page.Result.Columns;
        ResultSetCount = 1;
        RowCount = page.Result.Rows;
        Outcome = page.Outcome;
        ShowData(set, Columns, _sort, place);
        ShowResultViews();
        DisposeSets(previous, sorted);
        ListAllInPicker();
        ShownMayHaveChanged();
        // Only an earlier read's failure is over; a notice about the rows is still the user's to close.
        if (ErrorBar is { IsOpen: true, Severity: InfoBarSeverity.Error })
        {
            ClearErrorActions();
            ErrorBar.IsOpen = false;
        }
    }

    public void ShowReadFailed(QueryOutcome outcome)
    {
        if (outcome is QueryOutcome.Failed failed)
        {
            ShowError(failed.Error);
        }
        else
        {
            ShowError(Strings.Get("StatusTimedOut"));
        }
    }

    // As the Linux app lists a run: the first result shows as it comes, and the first failure once the run ends.
    public async Task ShowScriptAsync(ITabScriptRun run, ScriptLog log, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(run);
        ArgumentNullException.ThrowIfNull(log);
        ClearPlan();
        ClearComparison();
        ClearErrorActions();
        ErrorBar.IsOpen = false;
        Status(Strings.Get("StatusRunning"));
        LeaveScript();
        if (!SupportsResultTabs || !_held.Any(entry => entry.IsPinned))
        {
            Release();
        }
        else
        {
            ReleaseUnpinned();
        }
        ResultSetCount = 0;
        RowCount = 0;
        _droppedSets = 0;
        Outcome = null;
        RowsAffected = null;
        _milliseconds = null;
        _messages.Reset();
        ShowMessages();
        _pickedView = null;
        Placeholder.Text = Strings.Get("StatusRunning");
        _scriptRun = run;
        _log = log;
        AddLines(0);
        SelectView(ResultsView.Results);
        using var waiting = _wait.Begin();
        try
        {
            await ReadScriptAsync(run, log, cancellationToken).ConfigureAwait(true);
        }
        finally
        {
            if (ReferenceEquals(_log, log))
            {
                SettlePlaceholder();
            }
        }
    }

    private async Task ReadScriptAsync(ITabScriptRun run, ScriptLog log, CancellationToken cancellationToken)
    {
        await foreach (var scriptEvent in run.ReadEventsAsync(cancellationToken).ConfigureAwait(true))
        {
            if (!ReferenceEquals(_log, log))
            {
                // Another run or a close took the pane while this one was read.
                return;
            }

            var first = log.Apply(scriptEvent, out var released);
            foreach (var set in released)
            {
                run.ReleaseSet(set);
            }

            AddLines(first);
            if (first < log.Lines.Count)
            {
                _wait.End();
            }

            LetGoOf(log, released);
            for (var index = first; index < log.Lines.Count; index++)
            {
                if (log.Lines[index].Entry is { } entry && entry is ScriptEntry.Notice or ScriptEntry.NoticeLimitReached)
                {
                    _messages.Add(entry);
                    QueueMessages();
                }
            }

            if (ScriptList.SelectedIndex < 0 && log.FirstHeldFrom(first) is { } shown)
            {
                PickLine(shown);
            }

            if (scriptEvent is ScriptEvent.Finished)
            {
                FinishScript(log);
            }
        }
    }

    private void FinishScript(ScriptLog log)
    {
        ResultSetCount = log.ResultSetCount;
        RowCount = log.RowCount;
        Transaction = log.Transaction;
        RowsAffected = log.RowsAffected;
        Outcome = log.Outcome;
        var failure = log.FirstFailure;
        if (failure is not null || ScriptList.SelectedIndex < 0)
        {
            if (log.FirstToShow is { } shown)
            {
                PickLine(shown);
            }
            else
            {
                Placeholder.Text = Strings.Get("ResultsNoRows");
            }
        }

        ShowMessages();
        SelectView(_messages.ViewAtEnd(ResultSetCount > 0, _pickedView));
        var ran = log.Batches.Count;
        switch (Outcome)
        {
            case QueryOutcome.Completed completed:
                Status(Strings.Plural("StatusScriptDone", ran, ran, (long)completed.Elapsed.TotalMilliseconds));
                break;
            case QueryOutcome.Failed or QueryOutcome.TimedOut when failure is not null:
                ShowError(LineDetail(failure));
                if (failure.Entry is ScriptEntry.Failed refused)
                {
                    OfferFileAccess(refused.Error);
                }

                break;
            default:
                Status(Strings.Get("StatusCancelled"));
                break;
        }
    }

    // The list and the run it reads go; the set a line showed stays in the grid until the next run replaces it.
    private void LeaveScript()
    {
        if (_log is null)
        {
            return;
        }

        _log = null;
        _scriptRun = null;
        _listing = true;
        try
        {
            ScriptList.Items.Clear();
        }
        finally
        {
            _listing = false;
        }

        ShowResultViews();
    }

    private void AddLines(int first)
    {
        if (_log is not { } log)
        {
            return;
        }

        for (var index = first; index < log.Lines.Count; index++)
        {
            ScriptList.Items.Add(LineItem(log.Lines[index]));
        }

        ShowResultViews();
    }

    // The lines of the sets the kept limit let go of say so, and a grid that showed one moves to the newest held.
    private void LetGoOf(ScriptLog log, IReadOnlyList<int> released)
    {
        var shown = _picked?.Result.SetIndex;
        var showsReleased = false;
        foreach (var set in released)
        {
            if (log.LineOf(set) is { } index)
            {
                RefreshLine(index);
            }

            showsReleased |= set == shown;
        }

        if (showsReleased && log.NewestHeld is { } newest)
        {
            PickLine(newest);
        }
    }

    private void RefreshLine(int index)
    {
        if (_log is not { } log || index >= ScriptList.Items.Count)
        {
            return;
        }

        var selected = ScriptList.SelectedIndex == index;
        _listing = true;
        try
        {
            ScriptList.Items[index] = LineItem(log.Lines[index]);
            if (selected)
            {
                ScriptList.SelectedIndex = index;
            }
        }
        finally
        {
            _listing = false;
        }
    }

    private void OnScriptLinePicked(object sender, SelectionChangedEventArgs e)
    {
        if (!_listing && ScriptList.SelectedIndex >= 0)
        {
            ShowLine(ScriptList.SelectedIndex);
        }
    }

    private void PickLine(int index)
    {
        _listing = true;
        try
        {
            ScriptList.SelectedIndex = index;
        }
        finally
        {
            _listing = false;
        }

        ScriptList.ScrollIntoView(ScriptList.Items[index]);
        ShowLine(index);
    }

    // A result's rows show in the grid; any other line, or a result the run no longer keeps, says what it was.
    private void ShowLine(int index)
    {
        if (_log is not { } log || index < 0 || index >= log.Lines.Count)
        {
            return;
        }

        var line = log.Lines[index];
        if (line is { Kind: ScriptLineKind.Rows, Released: false, SetIndex: { } setIndex }
            && _scriptRun?.GetResultSet(setIndex) is { } set)
        {
            ClearComparison();
            var columns = set.GetColumns();
            var result = ScriptLog.Result(line, columns);
            var label = LineSummary(line);
            var item = SupportsResultTabs ? new ComboBoxItem { Content = label } : null;
            var held = new HeldSet(result, set, item, label);
            var (previous, sorted) = (_held, _sorted);
            var pinned = SupportsResultTabs ? previous.Where(entry => entry.IsPinned).ToList() : [];
            foreach (var keep in pinned)
            {
                keep.FromCurrentRun = false;
            }

            _held = [.. pinned, held];
            _picked = held;
            _sorted = null;
            Columns = columns;
            ShowData(set, columns, GridSort.None);
            ShowResultViews();
            DisposeSets(previous.Where(entry => !pinned.Contains(entry)).ToList(), sorted);
            SpillOffScreenPinned();
            ListAllInPicker();
            UpdateResultTabControls();
            ShownMayHaveChanged();
            Status(SetText(held.Result, (long)line.Elapsed.TotalMilliseconds));
            ResultPicked?.Invoke(this, EventArgs.Empty);
            return;
        }

        ClearComparison();
        if (SupportsResultTabs && _held.Any(entry => entry.IsPinned))
        {
            ReleaseUnpinned();
            Status(LineDetail(line));
        }
        else
        {
            Release();
            Placeholder.Text = LineDetail(line);
        }
    }

    private ListViewItem LineItem(ScriptLine line)
    {
        var (glyph, style) = line.Kind switch
        {
            ScriptLineKind.Rows or ScriptLineKind.Command => ("", "ScriptGlyphDone"),
            ScriptLineKind.Failed or ScriptLineKind.TimedOut => ("", "ScriptGlyphFailed"),
            ScriptLineKind.Warning or ScriptLineKind.NoticesCut => ("", "ScriptGlyphCaution"),
            ScriptLineKind.Notice => ("", "ScriptGlyphQuiet"),
            ScriptLineKind.Cancelled => ("", "ScriptGlyphQuiet"),
            _ => ("", "ScriptGlyphQuiet"),
        };
        var title = line.Batch is { } batch
            ? Strings.Format("ScriptLineTitle", batch + 1, line.Preview)
            : Strings.Get("ScriptLineWarningTitle");
        var detail = LineSummary(line);
        var icon = new FontIcon { Glyph = glyph, FontSize = 14, Style = (Style)Resources[style] };
        var heading = new TextBlock { Text = title, TextTrimming = TextTrimming.CharacterEllipsis };
        var summary = new TextBlock
        {
            Text = detail,
            TextTrimming = TextTrimming.CharacterEllipsis,
            Style = (Style)Resources["ScriptLineDetail"],
        };
        var texts = new StackPanel { Spacing = 2 };
        texts.Children.Add(heading);
        texts.Children.Add(summary);
        var row = new Grid { ColumnSpacing = 8, Padding = new Thickness(0, 6, 0, 6) };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        icon.VerticalAlignment = VerticalAlignment.Top;
        icon.Margin = new Thickness(0, 2, 0, 0);
        Grid.SetColumn(texts, 1);
        row.Children.Add(icon);
        row.Children.Add(texts);
        var item = new ListViewItem { Content = row };
        AutomationProperties.SetName(item, Strings.Format("JoinLabelValue", title, detail));
        ToolTipService.SetToolTip(item, line.Batch is { } sent && _log?.Statement(sent) is { } text ? text : detail);
        return item;
    }

    // The line's second row in the list: its counts and time, or its words cut to one line.
    private static string LineSummary(ScriptLine line)
    {
        var milliseconds = (long)line.Elapsed.TotalMilliseconds;
        return line.Entry switch
        {
            ScriptEntry.ResultSet when line.Released => Strings.Get("ScriptLineReleased"),
            ScriptEntry.ResultSet { TotalRows: { } total } set when ScriptLog.IsCut(set) =>
                Strings.Plural("ScriptLineRows", total, total, milliseconds),
            ScriptEntry.ResultSet set when ScriptLog.IsCut(set) =>
                Strings.Plural("ScriptLineRowsMore", set.Retained, set.Retained, milliseconds),
            ScriptEntry.ResultSet set => Strings.Plural("ScriptLineRows", set.Retained, set.Retained, milliseconds),
            ScriptEntry.Command { RowsAffected: { } affected } =>
                Strings.Plural("ScriptLineAffected", affected, affected, milliseconds),
            ScriptEntry.Command => Strings.Format("StatusDone", milliseconds),
            _ => LineDetail(line),
        };
    }

    // What a line says in full where its rows would show, as the error bar words a failure.
    private static string LineDetail(ScriptLine line) => line.Kind switch
    {
        ScriptLineKind.Rows => line.Released
            ? Strings.Get("ScriptLineReleased")
            : Strings.Get("ScriptLineGone"),
        ScriptLineKind.Command => LineSummary(line),
        ScriptLineKind.Notice when line.Entry is ScriptEntry.Notice notice =>
            Strings.Format("ScriptLineNotice", notice.Severity, notice.Message),
        ScriptLineKind.NoticesCut when line.Entry is ScriptEntry.NoticeLimitReached cut =>
            Strings.Plural("ScriptLineNoticesCut", cut.Retained, cut.Retained),
        ScriptLineKind.Failed when line.Entry is ScriptEntry.Failed failed => FailedText(failed),
        ScriptLineKind.TimedOut => Strings.Get("StatusTimedOut"),
        ScriptLineKind.Cancelled => Strings.Get("ScriptLineCancelled"),
        ScriptLineKind.Warning when line.Warning is { } warning => Strings.Format(
            warning.Construct switch
            {
                OpenConstruct.QuotedIdentifier => "ScriptWarningQuotedName",
                OpenConstruct.BlockComment => "ScriptWarningComment",
                OpenConstruct.DollarQuoted => "ScriptWarningDollarQuoted",
                _ => "ScriptWarningString",
            },
            line.WarningLine),
        _ => Strings.Get("ScriptLineNotRun"),
    };

    private static string FailedText(ScriptEntry.Failed failed) =>
        failed.Loss is { } loss ? SessionLossText.After(failed.Error, loss) : Strings.Error(failed.Error);

    // The run's sets replace unpinned ones from the last run; pinned sets stay first and may spill off heap.
    private void ShowRun(List<HeldSet> incoming, GridSort sort)
    {
        _wait.End();
        ClearComparison();
        var (held, sorted) = (_held, _sorted);
        var pinned = SupportsResultTabs ? held.Where(entry => entry.IsPinned).ToList() : [];
        foreach (var keep in pinned)
        {
            keep.FromCurrentRun = false;
        }

        var first = incoming[0];
        if (pinned.Count > 0)
        {
            // Mutate `incoming` in place so ReferenceEquals(_held, incoming) stays true for later events.
            incoming.InsertRange(0, pinned);
        }

        _held = incoming;
        _picked = first;
        _leaving = null;
        _sorted = null;
        Columns = first.Result.Columns;
        ShowData(first.Set, first.Result.Columns, sort);
        ShowResultViews();
        // The grid disposed the old set's cursor in SetData.
        DisposeSets(held.Where(entry => !pinned.Contains(entry)).ToList(), sorted);
        SpillOffScreenPinned();
        ListAllInPicker();
        UpdateResultTabControls();
        ShownMayHaveChanged();
    }

    private void Pick(HeldSet held)
    {
        ClearComparison();
        var sorted = _sorted;
        _picked = held;
        _sorted = null;
        Columns = held.Result.Columns;
        ShowData(held.Set, held.Result.Columns, GridSort.None);
        sorted?.Dispose();
        SpillOffScreenPinned();
        UpdateResultTabControls();
        ShownMayHaveChanged();
        if (_milliseconds is { } milliseconds)
        {
            Status(RowsText(held.Result, milliseconds));
        }

        ResultPicked?.Invoke(this, EventArgs.Empty);
    }

    // Once the run is shown the grid reads the set it shows, so that one stays until the run lets it go.
    private void DropSet(List<HeldSet> incoming, HeldSet gone)
    {
        if (ReferenceEquals(gone, _picked))
        {
            _leaving = gone;
            return;
        }

        incoming.Remove(gone);
        if (ReferenceEquals(_held, incoming))
        {
            RemoveFromPicker(gone.Item);
        }

        gone.Set.Dispose();
    }

    private void ShowAtEnd(RunResults results, Dictionary<RunResult, HeldSet> heldBy)
    {
        if (_picked is not { } picked
            || heldBy.GetValueOrDefault(results.ShownAtEnd(picked.Result)) is not { } shown
            || ReferenceEquals(shown, picked))
        {
            return;
        }

        Pick(shown);
        ShowPickedLabel();
    }

    // Never inside the picker's own SelectionChanged, so its list never changes while it takes a pick.
    private void LetGoOfLeaving()
    {
        if (_leaving is not { } leaving || ReferenceEquals(leaving, _picked))
        {
            return;
        }

        if (leaving.IsPinned)
        {
            _leaving = null;
            return;
        }

        _leaving = null;
        _held.Remove(leaving);
        RemoveFromPicker(leaving.Item);
        leaving.Set.Dispose();
    }

    private void RemoveFromPicker(ComboBoxItem? item)
    {
        _picking = true;
        try
        {
            if (item is not null)
            {
                ResultPicker.Items.Remove(item);
            }
        }
        finally
        {
            _picking = false;
        }

        UpdateResultTabControls();
    }

    private void ReleaseUnpinned()
    {
        ClearComparison();
        var pinned = _held.Where(entry => entry.IsPinned).ToList();
        var removed = _held.Where(entry => !entry.IsPinned).ToList();
        var sorted = _sorted;
        if (removed.Count == 0 && _picked is { IsPinned: true })
        {
            return;
        }
        foreach (var keep in pinned)
        {
            keep.FromCurrentRun = false;
        }

        _held = pinned;
        _leaving = null;
        _sorted = null;
        if (_picked is not null && !pinned.Contains(_picked))
        {
            _picked = pinned.Count > 0 ? pinned[0] : null;
        }

        if (_picked is { } next)
        {
            Columns = next.Result.Columns;
            ShowData(next.Set, next.Result.Columns, GridSort.None);
        }
        else
        {
            DropTints();
            ResultGrid.SetData(null);
            _sort = GridSort.None;
            QueueSummary();
            Columns = [];
        }

        ShowResultViews();
        DisposeSets(removed, sorted);
        ListAllInPicker();
        UpdateResultTabControls();
        ShownMayHaveChanged();
    }

    private void Release()
    {
        ClearComparison();
        var (held, sorted) = (_held, _sorted);
        DropTints();
        ResultGrid.SetData(null);
        _sort = GridSort.None;
        QueueSummary();
        _held = [];
        _picked = null;
        _leaving = null;
        _sorted = null;
        Columns = [];
        ShowResultViews();
        DisposeSets(held, sorted);
        ListAllInPicker();
        UpdateResultTabControls();
        ShownMayHaveChanged();
    }

    // Said once per new set and after the grid shows it, so a table tab's edits follow the rows they were made on.
    private void ShownMayHaveChanged()
    {
        if (!ReferenceEquals(_shown, ShownSet))
        {
            _shown = ShownSet;
            ShownSetChanged?.Invoke(this, EventArgs.Empty);
        }

        QueueJson();
    }

    // Each set shows in the table tab's layout from its first draw, so its widths fit the columns it shows.
    private void ShowData(ResultSet set, IReadOnlyList<ResultColumn> columns, GridSort sort, GridPlace? place = null)
    {
        var data = new ResultSetData(set, columns);
        IGridData shown = data;
        var frozen = 0;
        if (ShowsEdits)
        {
            var edited = new EditedGridData(data, GridEdits.None);
            if (Arrangement?.Invoke(columns) is { } arranged)
            {
                if (!arranged.IsIdentity(columns.Count))
                {
                    edited.Arrange(arranged.Order);
                }

                frozen = arranged.Frozen;
            }

            shown = edited;
        }

        if (place is not null)
        {
            ResultGrid.ReplaceData(shown, place);
        }
        else
        {
            ResultGrid.SetData(shown);
            ResultGrid.FrozenColumnCount = frozen;
        }

        Sort = sort;
        ShowTints(set);
        QueueSummary();
    }

    private static void DisposeSets(List<HeldSet> held, ResultSet? sorted)
    {
        sorted?.Dispose();
        foreach (var entry in held)
        {
            entry.Set.Dispose();
        }
    }

    private void ListAllInPicker()
    {
        _picking = true;
        try
        {
            ResultPicker.Items.Clear();
            foreach (var entry in _held)
            {
                if (entry.Item is { } item)
                {
                    item.Content = entry.DisplayLabel();
                    ResultPicker.Items.Add(item);
                }
            }

            ResultPicker.SelectedItem = _picked?.Item;
        }
        finally
        {
            _picking = false;
        }

        UpdateResultTabControls();
    }

    // Sets come one after another, so the first has ended by the time a second makes the picker appear.
    private void ListInPicker(ComboBoxItem item)
    {
        ResultPicker.Items.Add(item);
        if (_held.Count == 2)
        {
            ShowPickedLabel();
        }

        UpdateResultTabControls();
    }

    private void UpdateResultTabControls()
    {
        var showPicker = _held.Count > 1;
        var showActions = SupportsResultTabs && _picked is not null && !_showsPlan && !_showsComparison;
        ResultPicker.Visibility = showPicker ? Visibility.Visible : Visibility.Collapsed;
        ResultTabActions.Visibility = showActions ? Visibility.Visible : Visibility.Collapsed;
        ResultTabsBar.Visibility = (showPicker || showActions) && !_showsPlan ? Visibility.Visible : Visibility.Collapsed;
        if (!showActions || _picked is not { } picked)
        {
            return;
        }

        PinResultButton.IsChecked = picked.IsPinned;
        PinResultButton.Content = Strings.Get(picked.IsPinned ? "UnpinResult" : "PinResult");
        AutomationProperties.SetName(PinResultButton, Strings.Get(picked.IsPinned ? "UnpinResult" : "PinResult"));
        var comparableCount = _held.Count(entry => entry.Result.Columns.Count > 0);
        CompareResultsButton.Visibility = comparableCount >= 2 ? Visibility.Visible : Visibility.Collapsed;
        CloseResultButton.Visibility = !picked.IsPinned && _held.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
        var hasOtherUnpinned = _held.Any(entry => !entry.IsPinned && !ReferenceEquals(entry, picked));
        CloseOtherResultsButton.Visibility = hasOtherUnpinned ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnPinResultClicked(object sender, RoutedEventArgs e)
    {
        if (_picked is not { } picked)
        {
            return;
        }

        picked.IsPinned = !picked.IsPinned;
        _held.Remove(picked);
        if (picked.IsPinned)
        {
            var insertAt = _held.FindLastIndex(entry => entry.IsPinned) + 1;
            _held.Insert(insertAt, picked);
        }
        else
        {
            var firstUnpinned = _held.FindIndex(entry => !entry.IsPinned);
            _held.Insert(firstUnpinned < 0 ? _held.Count : firstUnpinned, picked);
        }

        ListAllInPicker();
    }

    private void OnCloseResultClicked(object sender, RoutedEventArgs e)
    {
        if (_picked is not { IsPinned: false } picked || _held.Count <= 1)
        {
            return;
        }

        ClearComparison();
        var index = _held.IndexOf(picked);
        _held.RemoveAt(index);
        if (ReferenceEquals(_leaving, picked))
        {
            _leaving = null;
        }

        var next = _held[Math.Min(index, _held.Count - 1)];
        Pick(next);
        picked.Set.Dispose();
        ListAllInPicker();
    }

    private void OnCloseOtherResultsClicked(object sender, RoutedEventArgs e)
    {
        if (_picked is not { } picked)
        {
            return;
        }

        ClearComparison();
        var removed = _held.Where(entry => !entry.IsPinned && !ReferenceEquals(entry, picked)).ToList();
        if (removed.Count == 0)
        {
            return;
        }

        _held.RemoveAll(entry => !entry.IsPinned && !ReferenceEquals(entry, picked));
        foreach (var entry in removed)
        {
            if (ReferenceEquals(_leaving, entry))
            {
                _leaving = null;
            }

            entry.Set.Dispose();
        }

        ListAllInPicker();
    }

    private void OnCompareResultsClicked(object sender, RoutedEventArgs e)
    {
        var comparable = _held.Where(entry => entry.Result.Columns.Count > 0).ToList();
        if (comparable.Count < 2)
        {
            return;
        }

        var strip = new ResultTabStrip();
        strip.ReplaceUnpinned([.. comparable.Select(entry => new ResultTabEntry(
            entry.Id, entry.BaseLabel, null, entry.IsPinned, IsComparable: true, entry.Result.Truncated))]);
        var labels = strip.DisplayLabels();
        var candidates = comparable
            .Select((entry, index) => new ComparisonCandidate(
                entry.Id, labels[index], entry.Set, entry.Result.Columns, entry.Result.Truncated))
            .ToList();
        var right = _picked is { } active && comparable.Contains(active) ? active : comparable[^1];
        var left = comparable.FirstOrDefault(entry => !ReferenceEquals(entry, right)) ?? comparable[0];
        CloseFind(refocus: false);
        _showsComparison = true;
        _comparisonView.Show(candidates, left.Id, right.Id);
        ShowResultViews();
        UpdateResultTabControls();
    }

    private void CloseComparison()
    {
        ClearComparison();
        ShowResultViews();
        UpdateResultTabControls();
    }

    private void ClearComparison()
    {
        if (!_showsComparison)
        {
            return;
        }

        _showsComparison = false;
        _comparisonView.Clear();
        _comparisonView.Visibility = Visibility.Collapsed;
        SpillOffScreenPinned();
    }

    private void SpillOffScreenPinned()
    {
        if (!SupportsResultTabs)
        {
            return;
        }

        long totalHeld = 0;
        var candidates = new List<(ResultSet Set, long Bytes)>();
        foreach (var entry in _held)
        {
            if (entry.IsPinned && !ReferenceEquals(entry, _picked))
            {
                var bytes = entry.Set.HeldBytes;
                totalHeld += bytes;
                if (bytes > 0 && !entry.Set.IsSpilled)
                {
                    candidates.Add((entry.Set, bytes));
                }
            }
        }

        if (totalHeld <= PinnedSpillBudgetBytes || candidates.Count == 0)
        {
            return;
        }

        var toSpill = new List<ResultSet>();
        foreach (var (set, bytes) in candidates)
        {
            if (totalHeld <= PinnedSpillBudgetBytes)
            {
                break;
            }

            toSpill.Add(set);
            totalHeld = Math.Max(0, totalHeld - bytes);
        }

        if (toSpill.Count == 0)
        {
            return;
        }

        var cacheDir = Path.Combine(Path.GetTempPath(), "TablePro", "spill");
        _ = Task.Run(() =>
        {
            try
            {
                Directory.CreateDirectory(cacheDir);
            }
            catch (IOException)
            {
                return;
            }

            foreach (var set in toSpill)
            {
                try
                {
                    _ = set.Spill(cacheDir);
                }
                catch (ObjectDisposedException)
                {
                }
                catch (TableProException)
                {
                }
            }
        });
    }

    // A closed ComboBox shows the content its selected item had when it was selected.
    private void ShowPickedLabel()
    {
        _picking = true;
        try
        {
            ResultPicker.SelectedItem = null;
            ResultPicker.SelectedItem = _picked?.Item;
        }
        finally
        {
            _picking = false;
        }
    }

    // The picker's own changes come back here too, which _picking turns away.
    private void OnResultPicked(object sender, SelectionChangedEventArgs e)
    {
        if (_picking
            || ResultPicker.SelectedItem is not ComboBoxItem item
            || _held.Find(entry => ReferenceEquals(entry.Item, item)) is not { } picked
            || ReferenceEquals(picked, _picked))
        {
            return;
        }

        Pick(picked);
        if (_leaving is not null)
        {
            // After the picker has taken the pick, since its list changes.
            DispatcherQueue.TryEnqueueUi(LetGoOfLeaving);
        }
    }

    private void Finish(QueryOutcome outcome, bool hasRows, long? affected)
    {
        if (!hasRows)
        {
            if (SupportsResultTabs && _held.Any(entry => entry.IsPinned))
            {
                ReleaseUnpinned();
            }
            else
            {
                Release();
            }
        }

        switch (outcome)
        {
            case QueryOutcome.Completed completed:
                var milliseconds = (long)completed.Elapsed.TotalMilliseconds;
                _milliseconds = milliseconds;
                if (_picked is { } picked)
                {
                    Status(RowsText(picked.Result, milliseconds));
                }
                else
                {
                    Placeholder.Text = affected is { } count
                        ? Strings.Format("ResultsAffected", count)
                        : Strings.Get("ResultsNoRows");
                    Status(Strings.Format("StatusDone", milliseconds));
                }

                break;
            case QueryOutcome.Failed:
                ShowReadFailed(outcome);
                Placeholder.Text = string.Empty;
                break;
            case QueryOutcome.TimedOut:
                ShowReadFailed(outcome);
                break;
            default:
                Status(WithDropped(Strings.Get("StatusCancelled")));
                break;
        }
    }

    private string RowsText(RunResult result, long milliseconds) => WithDropped(SetText(result, milliseconds));

    // One line says how many earlier sets the limit dropped, after the status of its own.
    private string WithDropped(string status) =>
        _droppedSets == 0 ? status : Strings.Plural("ResultsDropped", _droppedSets, status, _droppedSets);

    private string SetText(RunResult result, long milliseconds) =>
        RowsStatus?.Invoke(result.Rows, milliseconds, result.Truncated)
        ?? Strings.Format(
            result switch
            {
                { SizeLimit: not null, StoppedOnServer: true } => "StatusRowsSizeLimitedStopped",
                { SizeLimit: not null } => "StatusRowsSizeLimited",
                { StoppedOnServer: true } => "StatusRowsStopped",
                { Truncated: true } => "StatusRowsLimited",
                _ => "StatusRows",
            },
            result.Rows,
            milliseconds,
            result.SizeLimit / 1_000_000.0);

    // Notices that arrive together are laid out once, after the batch: a TextBox lays out all its text on each change.
    private void QueueMessages()
    {
        if (!_messagesQueued)
        {
            _messagesQueued = DispatcherQueue.TryEnqueueUi(ShowMessages);
        }
    }

    private void ShowMessages()
    {
        _messagesQueued = false;
        MessagesText.Text = _messages.Text;
        ViewBar.Visibility = _messages.IsEmpty ? Visibility.Collapsed : Visibility.Visible;
    }

    private void SelectView(ResultsView view)
    {
        _view = view;
        ViewBar.SelectedItem = view == ResultsView.Messages ? MessagesItem : ResultsItem;
        ResultsArea.Visibility = view == ResultsView.Results ? Visibility.Visible : Visibility.Collapsed;
        MessagesText.Visibility = view == ResultsView.Messages ? Visibility.Visible : Visibility.Collapsed;
        ShowResultViews();
        QueueSummary();
    }

    // The grid stays under the JSON view with its rows, selection and edits, so Data finds it as it was left.
    private void ShowResultViews()
    {
        var listed = _log is not null && !_showsPlan && !_showsComparison;
        ScriptList.Visibility = listed ? Visibility.Visible : Visibility.Collapsed;
        ScriptColumn.Width = new GridLength(listed ? 2 : 0, GridUnitType.Star);
        if (_showsPlan)
        {
            ResultGrid.Visibility = Visibility.Collapsed;
            _jsonView.Visibility = Visibility.Collapsed;
            _comparisonView.Visibility = Visibility.Collapsed;
            Placeholder.Visibility = Visibility.Collapsed;
            BottomBar.Visibility = Visibility.Collapsed;
            ResultTabsBar.Visibility = Visibility.Collapsed;
            _planView.Visibility = Visibility.Visible;
            return;
        }

        if (_showsComparison)
        {
            ResultGrid.Visibility = Visibility.Collapsed;
            _jsonView.Visibility = Visibility.Collapsed;
            _planView.Visibility = Visibility.Collapsed;
            Placeholder.Visibility = Visibility.Collapsed;
            BottomBar.Visibility = Visibility.Collapsed;
            _comparisonView.Visibility = Visibility.Visible;
            return;
        }

        _planView.Visibility = Visibility.Collapsed;
        _comparisonView.Visibility = Visibility.Collapsed;
        var shown = _picked is not null;
        ResultGrid.Visibility = shown && !_showsJson ? Visibility.Visible : Visibility.Collapsed;
        _jsonView.Visibility = shown && _showsJson ? Visibility.Visible : Visibility.Collapsed;
        Placeholder.Visibility = shown ? Visibility.Collapsed : Visibility.Visible;
        BottomBar.Visibility = shown && _view == ResultsView.Results ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnResultModeChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        var json = ReferenceEquals(sender.SelectedItem, JsonModeItem);
        // The bar's own first selection comes here while the pane is still being built.
        if (json == _showsJson)
        {
            return;
        }

        _showsJson = json;
        if (json)
        {
            CloseFind(refocus: false);
        }

        ShowResultViews();
        QueueSummary();
        QueueJson();
        if (!json)
        {
            // Written again from the rows as they stand the next time JSON is picked.
            _jsonView.Clear();
        }
    }

    // A tab's edits change what the selected cells, the JSON, the highlight rules and a find read.
    internal void RefreshSummary()
    {
        QueueSummary();
        QueueJson();
        TintedRowsChanged();
    }

    // A change stops the write before it, but arriving rows wait for the one under way, so a stream still gets written.
    private void QueueJson(bool rowsArrived = false)
    {
        if (rowsArrived && _jsonWrite is not null)
        {
            _jsonStale = true;
            return;
        }

        _jsonStale = false;
        _jsonWrite?.Cancel();
        _jsonWrite = null;
        if (!_showsJson)
        {
            return;
        }

        if (_picked is null || ResultGrid.Data is not { } data)
        {
            _jsonView.Clear();
            return;
        }

        var range = ResultGrid.SelectionRange;
        var (first, count) = ResultGrid.SelectionKind == SelectionKind.Rows && !range.IsEmpty
            ? (range.FirstRow, range.RowCount)
            : (0, int.MaxValue);
        var cancel = new CancellationTokenSource();
        _jsonWrite = cancel;
        _ = WriteJsonAsync(data, (data as EditedGridData)?.Edits, ShownSet, Columns, first, count, cancel);
    }

    private async Task WriteJsonAsync(IGridData data, GridEdits? edits, ResultSet? set,
        IReadOnlyList<ResultColumn> columns, int first, int count, CancellationTokenSource cancel)
    {
        try
        {
            await Task.Delay(JsonDelay, cancel.Token).ConfigureAwait(true);
            var (json, tree) = await Task.Run(() =>
            {
                // The cursor that reads each value's kind belongs to this thread, as the grid data's reader does.
                using var kinds = set is null ? null : new ResultSetKinds(set, columns.Count);
                var written = RowsJson.Write(data, edits, columns, kinds, first, count, cancel.Token);
                return (written, JsonTree.Parse(written.Text));
            }, cancel.Token).ConfigureAwait(true);
            if (ReferenceEquals(_jsonWrite, cancel))
            {
                _jsonView.Show(json, tree);
            }
            else
            {
                tree.Dispose();
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (ObjectDisposedException) when (cancel.IsCancellationRequested)
        {
            // The pane let go of the set while this read it.
        }
        catch (TableProException exception)
        {
            if (ReferenceEquals(_jsonWrite, cancel))
            {
                _jsonView.ShowFailure(Strings.Error(exception.Error));
            }
        }
        finally
        {
            var current = ReferenceEquals(_jsonWrite, cancel);
            if (current)
            {
                _jsonWrite = null;
            }

            cancel.Dispose();
            if (current && _jsonStale)
            {
                QueueJson();
            }
        }
    }

    // One cell says no more than itself, so the readout waits for two; each change stops the count before it.
    private void QueueSummary()
    {
        _summing?.Cancel();
        _summing = null;
        var range = ResultGrid.SelectionRange;
        if (_view != ResultsView.Results || _showsJson || ResultGrid.Data is not { } data || range.CellCount < 2)
        {
            ShowSummary(null);
            return;
        }

        var cancel = new CancellationTokenSource();
        _summing = cancel;
        _ = SumAsync(data, (data as EditedGridData)?.Edits, range, Rules(data), cancel);
    }

    private async Task SumAsync(
        IGridData data, GridEdits? edits, CellRange range, SummaryRule[] rules, CancellationTokenSource cancel)
    {
        try
        {
            // A drag or Shift+arrow moves the selection many times a second; only where it stops is counted.
            await Task.Delay(SummaryDelay, cancel.Token).ConfigureAwait(true);
            var summary = await Task.Run(() =>
            {
                using var reader = data is EditedGridData edited && edits is not null
                    ? edited.OpenReader(edits)
                    : data.OpenReader();
                return SelectionSummaries.Summarize(reader, range, rules, cancel.Token);
            }, cancel.Token).ConfigureAwait(true);
            if (ReferenceEquals(_summing, cancel))
            {
                ShowSummary(summary);
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (ObjectDisposedException) when (cancel.IsCancellationRequested)
        {
            // The host let go of the set while this read it.
        }
        catch (TableProException)
        {
            if (ReferenceEquals(_summing, cancel))
            {
                ShowSummary(null);
            }
        }
        finally
        {
            if (ReferenceEquals(_summing, cancel))
            {
                _summing = null;
            }

            cancel.Dispose();
        }
    }

    // Numeric columns are summed, a column the engine could not type only where its text reads as a number.
    private SummaryRule[] Rules(IGridData data)
    {
        var rules = new SummaryRule[data.ColumnCount];
        for (var column = 0; column < rules.Length; column++)
        {
            var source = data is EditedGridData edited ? edited.DataColumn(column) : column;
            rules[column] = source < Columns.Count ? Rule(Columns[source].ValueKind) : SummaryRule.CountOnly;
        }

        return rules;
    }

    private static SummaryRule Rule(ValueKind kind) => kind switch
    {
        ValueKind.Integer or ValueKind.UnsignedInteger or ValueKind.WideInteger or ValueKind.Float or ValueKind.Decimal
            => SummaryRule.Numeric,
        ValueKind.Other => SummaryRule.NumericIfParsable,
        _ => SummaryRule.CountOnly,
    };

    private void ShowSummary(SelectionSummary? summary)
    {
        _summary = summary;
        if (summary is null)
        {
            SummaryFlyout.Hide();
            SummaryButton.Visibility = Visibility.Collapsed;
            return;
        }

        var count = Number(summary.Values);
        var text = summary.Sum is { } sum
            ? Strings.Format("SummarySentence", Figure(sum), Figure(summary.Average), count)
            : Strings.Format("SummaryCountOnly", count);
        SummaryButton.Content = new TextBlock { Text = text, TextTrimming = TextTrimming.CharacterEllipsis };
        AutomationProperties.SetName(SummaryButton, text);
        ToolTipService.SetToolTip(SummaryButton, text);
        SummaryButton.Visibility = Visibility.Visible;
    }

    // Built as it opens, with a Copy for each figure, so a figure copies the digits it shows.
    private void OnSummaryOpening(object? sender, object e)
    {
        SummaryFigures.Children.Clear();
        SummaryFigures.RowDefinitions.Clear();
        SummaryFigures.ColumnDefinitions.Clear();
        if (_summary is not { } summary)
        {
            return;
        }

        SummaryFigures.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        SummaryFigures.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        SummaryFigures.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        List<(string Label, string Value)> figures =
        [
            ("SummaryCount", Number(summary.Values)),
            ("SummaryNumbers", Number(summary.Numbers)),
            ("SummaryEmpty", Number(summary.Empty)),
            ("SummaryNotANumber", Number(summary.NotANumber)),
        ];
        if (summary.Sum is not null)
        {
            figures.Add(("SummarySum", Figure(summary.Sum)));
            figures.Add(("SummaryAverage", Figure(summary.Average)));
            figures.Add(("SummaryMinimum", Figure(summary.Minimum)));
            figures.Add(("SummaryMaximum", Figure(summary.Maximum)));
        }

        foreach (var (label, value) in figures)
        {
            var row = SummaryFigures.RowDefinitions.Count;
            SummaryFigures.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var title = new TextBlock
            {
                Text = Strings.Get(label),
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
                VerticalAlignment = VerticalAlignment.Center,
            };
            var shown = new TextBlock
            {
                Text = value,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
                IsTextSelectionEnabled = true,
            };
            AutomationProperties.SetAutomationId(shown, label + "Value");
            AutomationProperties.SetName(shown, Strings.Format("JoinLabelValue", title.Text, value));
            var copy = new Button { Content = new SymbolIcon(Symbol.Copy), Padding = new Thickness(6) };
            AutomationProperties.SetName(copy, Strings.Format("SummaryCopy", title.Text));
            ToolTipService.SetToolTip(copy, Strings.Format("SummaryCopy", title.Text));
            copy.Click += (_, _) =>
            {
                if (!ClipboardText.TrySet(value))
                {
                    Status(Strings.Get("GridCopyFailed"));
                }
            };
            Grid.SetRow(title, row);
            Grid.SetRow(shown, row);
            Grid.SetColumn(shown, 1);
            Grid.SetRow(copy, row);
            Grid.SetColumn(copy, 2);
            SummaryFigures.Children.Add(title);
            SummaryFigures.Children.Add(shown);
            SummaryFigures.Children.Add(copy);
        }
    }

    private static string Number(long value) => value.ToString("N0", CultureInfo.CurrentCulture);

    private static string Figure(ExactDecimal? value) =>
        value is { } number ? number.Format(CultureInfo.CurrentCulture.NumberFormat, groupDigits: true) : string.Empty;

    private void OnViewChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        var view = ReferenceEquals(sender.SelectedItem, MessagesItem) ? ResultsView.Messages : ResultsView.Results;
        // SelectView's own change comes back here with the view it already set.
        if (view == _view)
        {
            return;
        }

        _pickedView = view;
        SelectView(view);
    }

    private void Status(string text) => StatusChanged?.Invoke(this, text);

    // Owned until replaced or closed; pinned entries survive subsequent runs and may spill to temp storage.
    private sealed class HeldSet(RunResult result, ResultSet set, ComboBoxItem? item, string baseLabel = "")
    {
        public Guid Id { get; } = Guid.NewGuid();

        public RunResult Result { get; } = result;

        public ResultSet Set { get; } = set;

        public ComboBoxItem? Item { get; } = item;

        public string BaseLabel { get; set; } = baseLabel;

        public bool IsPinned { get; set; }

        public bool FromCurrentRun { get; set; } = true;

        public string DisplayLabel() =>
            IsPinned ? Strings.Format("ResultPinnedLabel", BaseLabel) : BaseLabel;
    }
}
