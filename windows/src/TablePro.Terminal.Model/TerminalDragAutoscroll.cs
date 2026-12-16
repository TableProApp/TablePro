namespace TablePro.Terminal.Model;

// A selection drag past the top or bottom row scrolls the history at this pace while the pointer stays out there.
public static class TerminalDragAutoscroll
{
    public static readonly TimeSpan Interval = TimeSpan.FromMilliseconds(50);

    public const int MaxRows = 8;

    // Rows to scroll a tick, more the further out the pointer is: negative up into the history, positive down, zero
    // inside. `top` and `bottom` are the grid's edges in a view whose y grows downward.
    public static int Rows(double pointerY, double top, double bottom, double cellHeight)
    {
        if (cellHeight <= 0)
        {
            return 0;
        }

        if (pointerY < top)
        {
            return -Step(top - pointerY, cellHeight);
        }

        return pointerY > bottom ? Step(pointerY - bottom, cellHeight) : 0;
    }

    private static int Step(double overflow, double cellHeight) =>
        (int)Math.Min(MaxRows, Math.Floor(overflow / cellHeight) + 1);
}
