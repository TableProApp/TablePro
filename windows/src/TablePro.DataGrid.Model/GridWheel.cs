namespace TablePro.DataGrid.Model;

// Shift and the wheel scroll sideways, a notch going as far across as it goes down: Windows' lines, in rows.
public static class GridWheel
{
    // How long a turn takes to arrive.
    public static readonly TimeSpan Glide = TimeSpan.FromMilliseconds(220);

    // The part of the way a turn covers at once, before it slows into place.
    private const double Start = 0.25;

    // Added to the horizontal offset, unclamped: a turn toward the user is negative and moves right.
    // "One screen at a time" comes as uint.MaxValue lines, so a notch stops at one view.
    public static double Sideways(int delta, uint lines, double rowHeight, double viewWidth) =>
        -delta / 120.0 * Math.Min(lines * rowHeight, Math.Max(0, viewWidth));

    // The curve measured off the ScrollViewer's own turn downward: a quarter at once, then slower and slower.
    public static double Position(double from, double to, TimeSpan elapsed)
    {
        var left = 1 - Math.Clamp(elapsed / Glide, 0, 1);
        return to - ((to - from) * (1 - Start) * left * left);
    }
}
