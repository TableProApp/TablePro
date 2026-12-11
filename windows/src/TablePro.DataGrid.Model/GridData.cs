using TablePro.Interop;

namespace TablePro.DataGrid.Model;

// What the grid shows. RowCount may grow while rows arrive; the owner calls the grid's RowsChanged when it does.
public interface IGridData
{
    int RowCount { get; }

    int ColumnCount { get; }

    string GetColumnName(int column);

    // A reader belongs to the thread that opened it: the grid keeps one for its UI thread, a copy opens its own.
    IGridReader OpenReader();
}

public interface IGridReader : IDisposable
{
    // On, a cell's line breaks stay in its text, each as one LF; a reader that cannot keep them reads on one line.
    bool KeepsLineBreaks
    {
        get => false;
        set { }
    }

    // How dates, timestamps and clocks read; a reader of text that holds no typed date ignores it.
    GridDateFormat DateFormat
    {
        get => GridDateFormat.Iso;
        set { }
    }

    // Fills the block with the cells the data holds in the range, column by column, each cut at maxCharacters.
    void Read(int firstRow, int rowCount, int firstColumn, int columnCount, int maxCharacters, CellBlock block);

    // The whole value of a cell the window cut, for a copy. Null for SQL NULL.
    string? ReadWhole(int row, int column);
}
