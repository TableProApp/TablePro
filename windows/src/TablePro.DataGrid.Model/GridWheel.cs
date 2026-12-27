namespace TablePro.DataGrid.Model;

// How far Shift and the wheel scroll sideways, and how the turn gets there.
public static class GridWheel
{
    public static readonly TimeSpan GlideTime = TimeSpan.FromMilliseconds(220);

    private const double Notch = 120;

    // The part of the way a turn covers at once, before it slows into place.
    private const double Start = 0.25;

    // Added to the horizontal offset: a turn toward the user is negative and moves right. Windows' lines count as
    // rows, and a notch stops at one view, which "One screen at a time" always reaches.
    public static double Sideways(int delta, uint lines, double rowHeight, double viewWidth) =>
        -delta / Notch * Math.Min(lines * rowHeight, viewWidth);

    // The curve measured off the ScrollViewer's own turn downward. The last half pixel goes at once: a ScrollViewer
    // skips a move of a thousandth of a pixel, so a frame that close to the end left the columns short of it.
    public static double Position(double from, double to, TimeSpan elapsed)
    {
        var left = 1 - Math.Clamp(elapsed / GlideTime, 0, 1);
        var rest = (to - from) * (1 - Start) * left * left;
        return Math.Abs(rest) < 0.5 ? to : to - rest;
    }
}
