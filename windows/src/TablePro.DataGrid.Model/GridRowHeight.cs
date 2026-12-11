namespace TablePro.DataGrid.Model;

// The row heights Settings offers, as macOS offers them (windows/docs/decisions/0047-grid-display-settings.md).
public enum GridRowHeight
{
    Compact,
    Normal,
    Comfortable,
    Spacious,
}

public static class GridRowHeights
{
    // Normal is the 32 px row a 14 px font has had since the grid's gate; each step is the 4 px a macOS step is.
    public static double AtBaseFont(GridRowHeight height) => height switch
    {
        GridRowHeight.Compact => 28,
        GridRowHeight.Comfortable => 36,
        GridRowHeight.Spacious => 40,
        _ => 32,
    };
}
