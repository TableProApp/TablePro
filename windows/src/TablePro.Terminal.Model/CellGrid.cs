namespace TablePro.Terminal.Model;

// The cell lattice in device pixels: whole-pixel cells, so every row and column lands on the pixel grid, and the
// padding around them.
public sealed record CellGrid(int CellWidth, int CellHeight, int PaddingX, int PaddingY)
{
    // A font's advance and line height in DIPs at a scale, rounded up so no glyph is clipped.
    public static CellGrid FromFont(double advance, double lineHeight, double scale, double paddingDips)
    {
        var cellWidth = Math.Max(1, (int)Math.Ceiling(advance * scale - 0.01));
        var cellHeight = Math.Max(1, (int)Math.Ceiling(lineHeight * scale - 0.01));
        var padding = Math.Max(0, (int)Math.Round(paddingDips * scale));
        return new CellGrid(cellWidth, cellHeight, padding, padding);
    }

    // At least one of each, so a collapsed view still has a terminal behind it.
    public (int Columns, int Rows) Fit(int widthPixels, int heightPixels) => (
        Math.Max(1, (widthPixels - 2 * PaddingX) / CellWidth),
        Math.Max(1, (heightPixels - 2 * PaddingY) / CellHeight));

    // The cell under a point, held to the grid's bounds, as a drag past the edge selects to it.
    public (int X, int Y) CellAt(double xPixels, double yPixels, int columns, int rows)
    {
        var x = (int)Math.Floor((xPixels - PaddingX) / CellWidth);
        var y = (int)Math.Floor((yPixels - PaddingY) / CellHeight);
        return (Math.Clamp(x, 0, Math.Max(0, columns - 1)), Math.Clamp(y, 0, Math.Max(0, rows - 1)));
    }

    public double Left(int column) => PaddingX + column * (double)CellWidth;

    public double Top(int row) => PaddingY + row * (double)CellHeight;
}
