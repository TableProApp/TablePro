namespace TablePro.Terminal.Model.Tests;

public sealed class TerminalPointerMovesTests
{
    [Theory]
    [InlineData(true, true)]
    [InlineData(true, false)]
    [InlineData(false, false)]
    public void ASelectionDragKeepsThePointerWhateverTheProgramTracksAndShiftSays(bool mouseTracking, bool shift)
    {
        Assert.Equal(
            TerminalPointerMove.Drag,
            TerminalPointerMoves.Route(dragging: true, heldByProgram: false, mouseTracking, shift));
    }

    [Theory]
    [InlineData(false, true, false, false, TerminalPointerMove.Program)]
    [InlineData(false, true, true, true, TerminalPointerMove.Program)]
    [InlineData(false, false, true, false, TerminalPointerMove.Program)]
    [InlineData(false, false, true, true, TerminalPointerMove.Hover)]
    [InlineData(false, false, false, false, TerminalPointerMove.Hover)]
    public void WithNoDragAMoveGoesToTheProgramThatHoldsOrTracksIt(
        bool dragging, bool heldByProgram, bool mouseTracking, bool shift, TerminalPointerMove route)
    {
        Assert.Equal(route, TerminalPointerMoves.Route(dragging, heldByProgram, mouseTracking, shift));
    }
}
