using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.Terminal;

// What a shell or a program tells the app through its escape sequences: its prompts and the text it copies (core ADR
// 0139, docs/decisions/0055-terminal-shell-integration.md).
public sealed partial class TerminalControl
{
    // The terminal took the keyboard, its window in front; what asked for the user's attention has it.
    public event EventHandler? KeyboardTaken;

    // The shell marks its prompts and its primary screen shows; without marks the jumps and their menu items are gone.
    public bool HasPromptMarks => _session?.HasPromptMarks ?? false;

    private bool HasKeyboard => _focused && _windowActive;

    // Negative goes up, to an older prompt.
    public void JumpToPrompt(int count)
    {
        if (HasPromptMarks)
        {
            Scroll(new TerminalScroll.Prompt(count));
        }
    }

    public void SelectLastOutput()
    {
        try
        {
            _session?.SelectLastOutput();
        }
        catch (TableProException)
        {
            // A screen that changed under the menu has no output to select.
        }

        Invalidate();
    }

    // The core took the write while the terminal had the keyboard, which may have left since. A program asked for it, not
    // the user, so it stays out of Win+V and off other devices.
    private void TakeClipboardWrite(string text)
    {
        if (HasKeyboard)
        {
            ClipboardText.TrySet(text, inHistory: false);
        }
    }
}
