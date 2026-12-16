namespace TablePro.Terminal.Model;

public enum TerminalPointerMove
{
    // Extends the selection drag under way.
    Drag,

    // Reported to the program, which tracks the mouse.
    Program,

    // Moves over the screen, where a link can light up.
    Hover,
}

public static class TerminalPointerMoves
{
    // A selection drag keeps the pointer until release, so letting Shift go over a program that tracks the mouse hands
    // it no motion mid-drag. A button the program heard pressed keeps it there too.
    public static TerminalPointerMove Route(bool dragging, bool heldByProgram, bool mouseTracking, bool shift) =>
        (dragging, heldByProgram) switch
        {
            (true, false) => TerminalPointerMove.Drag,
            (_, true) => TerminalPointerMove.Program,
            _ when mouseTracking && !shift => TerminalPointerMove.Program,
            _ => TerminalPointerMove.Hover,
        };
}
