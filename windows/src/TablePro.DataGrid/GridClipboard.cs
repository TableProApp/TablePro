using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.DataGrid;

// The clipboard as a results grid's host copies to it and pastes from it: the text, and the core's cells beside it in
// GridCopy.CellsFormat, which keep each value and NULL as they were (windows/docs/decisions/0039).
public static class GridClipboard
{
    // False when the clipboard stayed held by another program.
    public static bool TrySet(string text, string? cells)
    {
        ArgumentNullException.ThrowIfNull(text);
        return ClipboardText.TrySet(text, cells is null ? null : (GridCopy.CellsFormat, cells));
    }

    // The cells a grid copy offered, else the text; null when the clipboard holds neither or does not answer.
    public static async Task<PasteSource?> TryGetAsync()
    {
        var (cells, text) = await ClipboardText.TryGetAsync(GridCopy.CellsFormat).ConfigureAwait(true);
        if (cells is not null)
        {
            return new PasteSource.Cells(cells);
        }

        return text is null ? null : new PasteSource.Text(text);
    }
}
