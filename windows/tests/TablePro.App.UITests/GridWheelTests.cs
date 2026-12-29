using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Fact]
    public void ShiftAndTheWheelScrollAResultSideways()
    {
        using var app = AppSession.Launch("Light");
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        // Every column three times over is wider than any window.
        app.TypeInto("Query 1", "SELECT *, *, * FROM Track");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: ", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 0, value => value == "1");
        // The name column: wider than one notch goes, so it is still in view afterwards and reports where it moved to.
        var start = CellOf(grid, 0, 1).BoundingRectangle;
        // The last rows to arrive widen the row numbers, which moves every column over in the next layout.
        Retry.WhileTrue(
            () =>
            {
                var before = start;
                start = CellOf(grid, 0, 1).BoundingRectangle;
                return start != before;
            },
            AppSession.Wait,
            throwOnTimeout: true);

        app.Front();
        var bounds = grid.BoundingRectangle;
        Mouse.MoveTo(bounds.X + (bounds.Width / 2), bounds.Y + (bounds.Height / 2));
        using (Keyboard.Pressing(VirtualKeyShort.SHIFT))
        {
            Mouse.Scroll(-1);
            // Moved left and no higher: a cell scrolled out of view reports an empty rectangle, at the far left.
            Assert.True(Retry.WhileFalse(
                () => CellOf(grid, 0, 1).BoundingRectangle is var now
                    && now.Width > 0 && now.X < start.X && now.Y == start.Y,
                AppSession.Wait,
                throwOnTimeout: false).Success);
            app.Screenshot("grid-shift-wheel");
            Mouse.Scroll(1);
            var end = start;
            Assert.True(
                Retry.WhileFalse(
                    () => (end = CellOf(grid, 0, 1).BoundingRectangle) == start,
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                $"The name column ended at {end}, not {start}.");
        }
    }
}
