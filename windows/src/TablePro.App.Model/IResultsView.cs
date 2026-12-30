using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

// The selection a keep-place reload restores once the new rows arrive.
public readonly record struct TableRefreshSelection(int? AnchorRow, int? FocusRow, bool Reset)
{
    public static TableRefreshSelection Keep { get; } = new(null, null, false);

    public static TableRefreshSelection Clear { get; } = new(null, null, true);
}

// What a keep-place reload checks right before replacing the rows on screen.
public sealed record QuietRunOptions(
    Func<bool> ShouldApply,
    Func<ResultSet?, TableRefreshSelection>? SelectRows = null);

// The results pane under a tab: it reads a run's events and owns the sets it shows.
public interface IResultsView
{
    // The grid shows a clicked sort at once, so a tab that does not run it sets this back.
    GridSort Sort { get; set; }

    IReadOnlyList<ResultColumn> Columns { get; }

    int ResultSetCount { get; }

    long RowCount { get; }

    // A sort of the rows held shows a copy, so its count is the shown set's, not the run's.
    long ShownRowCount { get; }

    TransactionState Transaction { get; }

    // Null from the start of each ShowRunAsync until its Finished arrives, so a run that never ends has none.
    QueryOutcome? Outcome { get; }

    // The counts the run's CommandCompleted events carried, summed; null when none carried one.
    long? RowsAffected { get; }

    ResultSet? ShownSet { get; }

    // The byte limit that cut the shown set, null when the set kept every row it read.
    long? SizeLimit { get; }

    event EventHandler? ShownSetChanged;

    // keptSets past 0 keeps only the run's newest sets, as Settings asks; it applies from this run on.
    Task ShowRunAsync(
        ITabRun run, GridSort sort, int visibleColumns, int keptSets, CancellationToken cancellationToken);

    // Reads a run without flashing "Running..." and drops its rows if options.ShouldApply returns false.
    // Returns true when the run's rows replaced the ones shown (or failed/ended empty); false when dropped.
    async Task<bool> ShowQuietRunAsync(
        ITabRun run,
        GridSort sort,
        int visibleColumns,
        QuietRunOptions options,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(options);
        if (!options.ShouldApply())
        {
            return false;
        }
        await ShowRunAsync(run, sort, visibleColumns, keptSets: 0, cancellationToken).ConfigureAwait(true);
        return true;
    }

    // Lists one line per result of each batch as it reports, filling log; picking a line shows its set. The counts
    // above follow the log once its Finished arrives.
    Task ShowScriptAsync(ITabScriptRun run, ScriptLog log, CancellationToken cancellationToken);

    // False when no set is shown, or a run or a pick replaced it while the rows were being sorted.
    Task<bool> SortHeldRowsAsync(GridSort sort, CancellationToken cancellationToken);

    void ShowError(CoreError failure);

    void Clear();
}
