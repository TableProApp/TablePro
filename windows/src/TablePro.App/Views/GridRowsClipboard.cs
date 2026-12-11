using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.DataGrid.Model;
using TablePro.Interop;
using GridCopy = TablePro.Interop.GridCopy;

namespace TablePro.App.Views;

// A results grid's Copy As, the cells its plain copies offer and its paste of rows, alike in a table tab and a query tab
// (windows/docs/decisions/0039).
internal sealed class GridRowsClipboard
{
    private readonly ResultsPane _results;
    private readonly IRowsClipboard _model;
    private readonly Action<string> _status;
    private readonly Func<bool> _commitOpenEdits;
    private readonly Func<EditRefusal, string?> _refusalText;
    private bool _pasting;

    public GridRowsClipboard(
        ResultsPane results,
        IRowsClipboard model,
        Action<string> status,
        Func<bool> commitOpenEdits,
        Func<EditRefusal, string?> refusalText)
    {
        _results = results;
        _model = model;
        _status = status;
        _commitOpenEdits = commitOpenEdits;
        _refusalText = refusalText;
        results.GridView.CopyCells = Cells;
        results.GridView.PasteRequested += async (_, _) => await PasteAsync().ConfigureAwait(true);
    }

    private DataGridView Grid => _results.GridView;

    public bool CanCopyAs(CopyAs format) => Grid.RowCount > 0 && _model.CanCopyAs(format);

    public bool CanPaste => _model.CanPaste;

    public async Task CopyAsAsync(CopyAs format)
    {
        var range = Grid.SelectionRange;
        if (range.IsEmpty || Grid.RowCount == 0)
        {
            return;
        }

        var (rows, columns) = Picked(range);
        // The one column a cell range covers, else the focused cell's, as macOS picks an IN list's column.
        var inColumn = _results.DataColumn(range.ColumnCount == 1 ? range.FirstColumn : Grid.FocusedColumn);
        if (_model.CopyAs(format, rows, columns, inColumn) is not { } pending)
        {
            return;
        }

        var turn = Grid.BeginCopy();
        GridCopy copy;
        try
        {
            copy = await Task.Run(pending.Render).ConfigureAwait(true);
            if (!Grid.IsLatestCopy(turn))
            {
                return;
            }

            if (!pending.IsCurrent())
            {
                _status(Strings.Get("GridCopyChanged"));
                return;
            }
        }
        catch (TableProException exception)
        {
            _status(Strings.Error(exception.Error));
            return;
        }
        catch (ObjectDisposedException)
        {
            // The tab let go of the rows while they were copied.
            return;
        }

        if (!GridClipboard.TrySet(copy.Text, copy.Cells))
        {
            _status(Strings.Get("GridCopyFailed"));
        }
        else if (copy.Skipped > 0)
        {
            _status(Strings.Plural("GridCopyLeftOut", copy.Skipped, copy.Skipped));
        }
    }

    // Ctrl+V, Edit > Paste and the grid's menu: the cells a grid copy offered, else the text, from the focused cell on.
    public async Task PasteAsync()
    {
        if (_pasting || !_commitOpenEdits())
        {
            return;
        }

        _pasting = true;
        try
        {
            // Where the paste goes is where it was asked for, whatever the focus does while the clipboard is read.
            Show(await _model.PasteAsync(ReadClipboardAsync, Target()).ConfigureAwait(true));
        }
        finally
        {
            _pasting = false;
        }
    }

    private static async Task<(PasteSource? Source, PasteOutcome? Ended)> ReadClipboardAsync()
    {
        var read = await GridClipboard.TryGetAsync().ConfigureAwait(true);
        return read.Kind switch
        {
            GridPasteKind.Read => (read.Source, null),
            GridPasteKind.TooLarge => (null, PasteOutcome.TooLarge.Instance),
            GridPasteKind.Failed => (null, PasteOutcome.Failed.Instance),
            _ => (null, PasteOutcome.NoRows.Instance),
        };
    }

    private PasteTarget Target()
    {
        var grid = Grid;
        var focused = grid.RowCount > 0 && grid.FocusedColumn >= 0 && grid.FocusedColumn < grid.ColumnCount
            ? grid.FocusedColumn
            : -1;
        var from = Math.Max(0, focused);
        int[] inOrder = [.. Enumerable.Range(from, Math.Max(0, grid.ColumnCount - from)).Select(_results.DataColumn)];
        return focused < 0
            ? new PasteTarget(-1, -1, inOrder)
            : new PasteTarget(grid.FocusedRow, _results.DataColumn(focused), inOrder);
    }

    private void Show(PasteOutcome outcome)
    {
        switch (outcome)
        {
            case PasteOutcome.Pasted pasted:
                SelectNewRows(pasted.FirstRow, pasted.Count);
                _status(Strings.Sentences(
                    Strings.Plural("PastedRows", pasted.Count, pasted.Count),
                    pasted.Skipped > 0 ? Strings.Plural("PasteLeftOut", pasted.Skipped, pasted.Skipped) : null));
                break;
            case PasteOutcome.ValueSet or PasteOutcome.Cancelled:
                break;
            case PasteOutcome.NoRows:
                _status(Strings.Get("PasteNoRows"));
                break;
            case PasteOutcome.TooLarge:
                _status(Strings.Get("PasteTooLarge"));
                break;
            case PasteOutcome.Failed:
                _status(Strings.Get("PasteFailed"));
                break;
            case PasteOutcome.TooWide wide:
                _status(Strings.Format("PasteTooWide", wide.Line, wide.Limit));
                break;
            case PasteOutcome.Refused refused:
                _status(FaultText(refused.Fault));
                break;
            case PasteOutcome.Changed:
                _status(Strings.Get("PasteChanged"));
                break;
            case PasteOutcome.Rejected rejected:
                if (_refusalText(rejected.Refusal) is { } text)
                {
                    _status(text);
                }

                break;
            default:
                _status(Strings.Get("PasteUnreadable"));
                break;
        }
    }

    // The new rows follow the data, selected with the first in view, as a duplicate's copies are.
    private void SelectNewRows(int first, long count)
    {
        var grid = Grid;
        var last = (int)Math.Min(grid.RowCount - 1, first + count - 1);
        if (first < 0 || last < first)
        {
            return;
        }

        grid.SelectRows(last, extend: false);
        grid.SelectRows(first, extend: true);
        grid.Focus(FocusState.Programmatic);
    }

    // Called on the UI thread for a plain copy; a copy whose cells the core cannot render still copies its text.
    private Func<string?>? Cells(CellRange range, bool withHeaders)
    {
        var (rows, columns) = Picked(range);
        if (_model.CopyCells(rows, columns, withHeaders) is not { } cells)
        {
            return null;
        }

        return () =>
        {
            try
            {
                return cells();
            }
            catch (TableProException)
            {
                return null;
            }
            catch (ObjectDisposedException)
            {
                return null;
            }
        };
    }

    private (int[] Rows, int[] Columns) Picked(CellRange range) =>
    (
        [.. Enumerable.Range(range.FirstRow, range.RowCount)],
        [.. Enumerable.Range(range.FirstColumn, range.ColumnCount).Select(_results.DataColumn)]
    );

    private static string FaultText(CsvRowFault fault)
    {
        var reason = Strings.Get("Error_" + fault.Reason.Replace('.', '_'));
        return Strings.Format(
            "ImportCsvRowFault",
            fault.Line,
            fault.Column,
            CsvImportForm.Clip(fault.Text),
            reason.Length > 0 ? reason : Strings.Get("ImportCsvRowFaultUnknown"));
    }
}
