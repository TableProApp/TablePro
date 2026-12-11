using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.DataGrid;

public enum GridPasteKind
{
    Read,
    Empty,
    TooLarge,
    Failed,
}

// What a paste found: the source to read, or why there is none.
public sealed record GridPaste(GridPasteKind Kind, PasteSource? Source = null);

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

    // The cells a grid copy offered, else the text, read only up to what a paste takes.
    public static async Task<GridPaste> TryGetAsync()
    {
        var read = await ClipboardText.TryGetAsync(GridCopy.CellsFormat, PasteSource.ByteLimit).ConfigureAwait(true);
        return read.Kind switch
        {
            ClipboardReadKind.Data => new GridPaste(GridPasteKind.Read, new PasteSource.Cells(read.Value!)),
            ClipboardReadKind.Text => new GridPaste(GridPasteKind.Read, new PasteSource.Text(read.Value!)),
            ClipboardReadKind.TooLarge => new GridPaste(GridPasteKind.TooLarge),
            ClipboardReadKind.Failed => new GridPaste(GridPasteKind.Failed),
            _ => new GridPaste(GridPasteKind.Empty),
        };
    }
}
