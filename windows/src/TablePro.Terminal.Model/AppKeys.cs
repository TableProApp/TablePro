namespace TablePro.Terminal.Model;

// Where a key pressed in a focused terminal goes.
public enum KeyRoute
{
    // Encoded and sent to the program, and kept from every accelerator.
    Program,

    // Left to the app: the tab strip's keys, the window's and the app's Ctrl+Shift chords.
    App,

    Copy,
    Paste,
    SelectAll,
    Find,
    ScrollPageUp,
    ScrollPageDown,
    ScrollLineUp,
    ScrollLineDown,
    ScrollTop,
    ScrollBottom,

    // The app's only while the shell marks its prompts.
    PreviousPrompt,
    NextPrompt,
}

// The app keeps only keys a terminal program has no use for, so Ctrl+C, Ctrl+W, Ctrl+T, F5, F6, F10 and Alt+letter reach
// the shell (docs/decisions/0048-terminal-tabs.md, Keys).
public static class AppKeys
{
    public const ushort BackquoteScanCode = 0x29;

    private const ushort Tab = 0x09;
    private const ushort PageUp = 0x21;
    private const ushort PageDown = 0x22;
    private const ushort End = 0x23;
    private const ushort Home = 0x24;
    private const ushort Left = 0x25;
    private const ushort Up = 0x26;
    private const ushort Right = 0x27;
    private const ushort Down = 0x28;
    private const ushort Insert = 0x2D;
    private const ushort KeyA = 0x41;
    private const ushort KeyC = 0x43;
    private const ushort KeyF = 0x46;
    private const ushort KeyV = 0x56;
    private const ushort F4 = 0x73;
    private const ushort F10 = 0x79;
    private const ushort Apps = 0x5D;
    private const ushort Digit1 = 0x31;
    private const ushort Digit9 = 0x39;

    public static KeyRoute Route(ushort virtualKey, ushort scanCode, KeyModifiers held, bool hasSelection)
    {
        var control = (held & KeyModifiers.Control) != 0;
        var shift = (held & KeyModifiers.Shift) != 0;
        var alt = (held & KeyModifiers.Alt) != 0;
        var windows = (held & KeyModifiers.Windows) != 0;

        // The context menu's keys open the terminal's menu, the one way a keyboard reaches it.
        if (virtualKey == Apps || (virtualKey == F10 && shift && !control && !alt))
        {
            return KeyRoute.App;
        }

        // AltGr and the Windows key's chords are the layout's and the system's.
        if (windows || (control && alt))
        {
            return windows ? KeyRoute.App : KeyRoute.Program;
        }

        if (alt)
        {
            return virtualKey == F4 ? KeyRoute.App : KeyRoute.Program;
        }

        if (shift && !control)
        {
            return virtualKey switch
            {
                Insert => KeyRoute.Paste,
                PageUp => KeyRoute.ScrollPageUp,
                PageDown => KeyRoute.ScrollPageDown,
                Home => KeyRoute.ScrollTop,
                End => KeyRoute.ScrollBottom,
                _ => KeyRoute.Program,
            };
        }

        if (!control)
        {
            return KeyRoute.Program;
        }

        if (scanCode == BackquoteScanCode || virtualKey is Tab or F4 || virtualKey is >= Digit1 and <= Digit9)
        {
            return KeyRoute.App;
        }

        if (shift)
        {
            return virtualKey switch
            {
                KeyC => KeyRoute.Copy,
                KeyV => KeyRoute.Paste,
                KeyA => KeyRoute.SelectAll,
                KeyF => KeyRoute.Find,
                Up => KeyRoute.ScrollLineUp,
                Down => KeyRoute.ScrollLineDown,
                Left => KeyRoute.PreviousPrompt,
                Right => KeyRoute.NextPrompt,
                _ => KeyRoute.App,
            };
        }

        return virtualKey switch
        {
            KeyC when hasSelection => KeyRoute.Copy,
            KeyV => KeyRoute.Paste,
            Insert => KeyRoute.Copy,
            _ => KeyRoute.Program,
        };
    }
}
