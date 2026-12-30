using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

// What the tab's view and its workspace say of a refresh now.
public readonly record struct AutoRefreshHost(
    bool WindowIsVisible,
    bool IsSelected,
    bool IsConnected,
    bool ShowsRows,
    bool HoldsTransaction,
    bool HasPendingDrops,
    bool HasOpenPopup,
    bool IsDragging,
    bool HasSelection);

// The rows shown, read again on a timer. The read runs beside everything else in the tab, so a page turn, an edit or
// a save never waits for it, and its rows go in only if a refresh may still run once they are here.
public sealed partial class TableTab
{
    // As macOS: past this many rows, finding each one by key would hold the window up.
    private const int MostKeyedRows = 50_000;

    // The read a tick started, until its rows are in or dropped.
    private CancellationTokenSource? _readingInPlace;

    private bool _hasLoaded;

    // The interval or the reason it waits changed, which the menus show.
    public event EventHandler? AutoRefreshChanged;

    // The wait for the next tick starts over: another interval, or a refresh the user asked for.
    public event EventHandler? AutoRefreshRestarted;

    // For this tab while it is open, as on macOS; the session file does not keep it.
    public TableAutoRefreshInterval AutoRefreshInterval { get; private set; } = TableAutoRefreshInterval.Off;

    // Why the last tick read nothing, where that is worth a word.
    public TableAutoRefreshPause? AutoRefreshPause { get; private set; }

    // The rows change under the user, who asked for nothing, so what they are at in them stays.
    public bool IsShowingInPlace { get; private set; }

    public void SetAutoRefreshInterval(TableAutoRefreshInterval interval)
    {
        if (_work.IsClosed || AutoRefreshInterval == interval)
        {
            return;
        }

        StopReadInPlace();
        ShowAutoRefresh(interval, null);
        AutoRefreshRestarted?.Invoke(this, EventArgs.Empty);
    }

    public void StopReadInPlace() => _readingInPlace?.Cancel();

    public async Task AutoRefreshTickAsync()
    {
        if (_readingInPlace is not null || !TableAutoRefresh.IsOn(AutoRefreshInterval) || !MayAutoRefresh())
        {
            return;
        }

        var failed = false;
        await _work.RunAsync(async closing => failed = !await ReadInPlaceAsync(closing).ConfigureAwait(true))
            .ConfigureAwait(true);
        if (failed)
        {
            MayAutoRefresh(previousTickFailed: true);
        }
    }

    private bool MayAutoRefresh(bool previousTickFailed = false)
    {
        var host = _view.AutoRefreshHost;
        var decision = TableAutoRefresh.Evaluate(new TableAutoRefreshGate
        {
            IsTableTab = !_work.IsClosed,
            PreviousTickFailed = previousTickFailed,
            HasLoaded = _hasLoaded,
            WindowIsVisible = host.WindowIsVisible,
            IsSelectedInWindow = host.IsSelected,
            IsConnected = host.IsConnected,
            IsDataView = host.ShowsRows,
            HoldsTransaction = host.HoldsTransaction,
            HoldsUnsavedWork = HasUnsavedChanges,
            HasSidebarDataWork = host.HasPendingDrops,
            IsEditingCell = _view.HasOpenEdit,
            GridHoldsTransientUi = host.HasOpenPopup,
            GridIsTrackingInteraction = host.IsDragging,
            IsLoading = IsRunning || IsSaving || StructureBusy,
            IsCountPending = IsCounting,
            HasSelection = host.HasSelection,
            HasPrimaryKey = _tableEditor is { } editor && editor.Columns.Any(column => column.PrimaryKey),
        });
        switch (decision)
        {
            case TableAutoRefreshDecision.Refresh:
                ShowAutoRefresh(AutoRefreshInterval, null);
                return true;
            case TableAutoRefreshDecision.Wait { Pause: var pause }:
                ShowAutoRefresh(AutoRefreshInterval, TableAutoRefresh.HasNote(pause) ? pause : null);
                return false;
            default:
                EndAutoRefresh();
                return false;
        }
    }

    private void EndAutoRefresh() => ShowAutoRefresh(TableAutoRefreshInterval.Off, null);

    private void ShowAutoRefresh(TableAutoRefreshInterval interval, TableAutoRefreshPause? pause)
    {
        if ((AutoRefreshInterval, AutoRefreshPause) == (interval, pause))
        {
            return;
        }

        (AutoRefreshInterval, AutoRefreshPause) = (interval, pause);
        AutoRefreshChanged?.Invoke(this, EventArgs.Empty);
    }

    // False when the read failed. One stopped, or whose rows came at a bad time, leaves the next tick to try.
    private async Task<bool> ReadInPlaceAsync(CancellationToken closing)
    {
        using var reading = CancellationTokenSource.CreateLinkedTokenSource(closing);
        _readingInPlace = reading;
        ITabRun? run = null;
        try
        {
            var read = await _session.ReadTablePageAsync(
                    Table,
                    Ordered(_shownSort),
                    _shownFilter,
                    _page.Size,
                    _page.Offset,
                    _resumes.GetValueOrDefault(_page.Offset),
                    reading.Token)
                .ConfigureAwait(true);
            run = read.Run;
            var (page, outcome) = await ReadPageAsync(read, reading.Token).ConfigureAwait(true);
            reading.Token.ThrowIfCancellationRequested();
            if (outcome is QueryOutcome.Failed or QueryOutcome.TimedOut)
            {
                _results.ShowReadFailed(outcome);
                OfferReadAgain(_shownSort, _shownFilter, _page.Offset, recount: false);
                return false;
            }

            if (page is not null && outcome is QueryOutcome.Completed completed && MayAutoRefresh())
            {
                var next = read.NextPage?.Invoke();
                run = null;
                ShowInPlace(read, page, completed, next);
            }

            return true;
        }
        catch (OperationCanceledException)
        {
            return true;
        }
        catch (TableProException) when (reading.IsCancellationRequested)
        {
            return true;
        }
        catch (TableProException exception)
        {
            _results.ShowReadFailed(new QueryOutcome.Failed(exception.Error));
            OfferReadAgain(_shownSort, _shownFilter, _page.Offset, recount: false);
            return false;
        }
        finally
        {
            _readingInPlace = null;
            run?.Cancel();
            run?.Dispose();
        }
    }

    private static async Task<(RunResult? Page, QueryOutcome? Outcome)> ReadPageAsync(
        TablePageRead read, CancellationToken cancellationToken)
    {
        var results = new RunResults(string.Empty, string.Empty);
        RunResult? page = null;
        QueryOutcome? outcome = null;
        await foreach (var queryEvent in read.Run.ReadEventsAsync(cancellationToken).ConfigureAwait(true))
        {
            switch (queryEvent)
            {
                case QueryEvent.ResultSetStarted started:
                    page ??= results.Add(started.SetIndex, [.. started.Columns.Take(read.VisibleColumns)], out _);
                    break;
                case QueryEvent.Finished finished:
                    outcome = finished.Outcome;
                    break;
                default:
                    results.Apply(queryEvent);
                    break;
            }
        }

        return (page, outcome);
    }

    private void ShowInPlace(TablePageRead read, RunResult page, QueryOutcome.Completed completed, IPageResume? next)
    {
        var set = read.Run.GetResultSet(page.SetIndex);
        var place = PlaceIn(set, page.Rows);
        var shown = _run;
        _run = read.Run;
        IsShowingInPlace = true;
        try
        {
            _results.ShowInPlace(new PageRows(set, page, completed), place);
            KeepResume(_page.At(_page.Offset).NextOffset, next);
            _page = _page with
            {
                Rows = page.Rows,
                Total = TotalWith(page),
                EndsTable = !read.CanSeek && next is null,
                CutForSize = page.SizeLimit is not null,
            };
            // The time stays that of the read the user asked for, or a screen reader would say the status on each tick.
            Finished = new PageRun(Finished?.Milliseconds ?? (long)completed.Elapsed.TotalMilliseconds, page.Truncated);
            BindEdits();
        }
        finally
        {
            IsShowingInPlace = false;
            shown?.Dispose();
        }

        _view.UpdatePager();
    }

    // No tick counts the table, but a short page ends it, and rows past the total say the count is out of date.
    private long? TotalWith(RunResult page)
    {
        var last = _page.Offset + page.Rows;
        if (!_page.CanSeek || page.SizeLimit is not null)
        {
            return _page.Total;
        }

        if (page.Rows < _page.Size)
        {
            return page.Rows > 0 || _page.Offset == 0 ? last : null;
        }

        return _page.Total < last ? null : _page.Total;
    }

    private GridPlace PlaceIn(ResultSet? next, long rowCount)
    {
        var place = _results.Place;
        var (shown, shownCount) = (_results.ShownSet, _results.ShownRowCount);
        if (_tableEditor is { } editor
            && Math.Max(rowCount, shownCount) <= MostKeyedRows
            && Keys(editor, shown, shownCount) is { } before
            && Keys(editor, next, rowCount) is { } after)
        {
            return RowKeys.Follow(place, before, after);
        }

        // By position alone, a range would come to hold other rows than the ones selected.
        return place.Kind == SelectionKind.All ? place : place.FocusOnly(place.FocusRow);
    }

    private static IReadOnlyList<string>? Keys(ITableEditor editor, ResultSet? rows, long rowCount) =>
        RowKeys.Read(
            editor.Columns,
            (int)rowCount,
            (column, firstRow, count) => editor.GetStoredValues(rows, column, firstRow, count));
}
