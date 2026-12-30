namespace TablePro.DataGrid.Model;

// Where a grid stands, for data read again in place. FirstRow is the first row in view, null while the view is at the
// top. AnchorRow is the other end of the selection, null for the focused cell alone.
public sealed record GridPlace(int? FirstRow, int? AnchorRow, int FocusRow, SelectionKind Kind)
{
    public GridPlace FocusOnly(int row) => this with { AnchorRow = null, FocusRow = row, Kind = SelectionKind.Cells };
}
