using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // For #5668 only: many notches there and back, and where each one that went wrong ended.
    [Theory]
    [InlineData(1)]
    [InlineData(2)]
    [InlineData(3)]
    [InlineData(4)]
    [InlineData(5)]
    [InlineData(6)]
    public void ProbeNotches(int launch)
    {
        using var app = AppSession.Launch("Light");
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", "SELECT *, *, * FROM Track");
        app.Chord(
            () => app.Find("QueryStatus").Name.StartsWith("Rows: ", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 0, value => value == "1");
        app.Front();
        var bounds = grid.BoundingRectangle;
        Mouse.MoveTo(bounds.X + (bounds.Width / 2), bounds.Y + (bounds.Height / 2));
        // Rows above the view, so a turn that lost its Shift moves the cell down.
        Mouse.Scroll(-2);
        Thread.Sleep(1500);
        var start = CellOf(grid, 9, 1).BoundingRectangle;
        var wrong = new List<string>();
        for (var turn = 0; turn < 12; turn++)
        {
            using (Keyboard.Pressing(VirtualKeyShort.SHIFT))
            {
                Mouse.Scroll(-1);
                Settle("there", now => now.X < start.X && now.Y == start.Y);
                Thread.Sleep(700);
                Mouse.Scroll(1);
                Settle("back", now => now == start);
            }

            void Settle(string way, Func<System.Drawing.Rectangle, bool> done)
            {
                var now = start;
                if (!Retry.WhileFalse(
                        () => done(now = CellOf(grid, 9, 1).BoundingRectangle),
                        TimeSpan.FromSeconds(4),
                        throwOnTimeout: false).Success)
                {
                    wrong.Add($"launch {launch} turn {turn} {way}: {now}, start {start}");
                }
            }
        }

        Assert.True(wrong.Count == 0, string.Join("\n", wrong));
    }
}
