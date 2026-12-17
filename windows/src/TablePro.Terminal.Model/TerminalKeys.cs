using static TablePro.Terminal.Model.GhosttyKey;

namespace TablePro.Terminal.Model;

// The modifiers held with a key, sides apart.
[Flags]
public enum KeyModifiers
{
    None = 0,
    LeftShift = 1 << 0,
    RightShift = 1 << 1,
    LeftControl = 1 << 2,
    RightControl = 1 << 3,
    LeftAlt = 1 << 4,
    RightAlt = 1 << 5,
    LeftWindows = 1 << 6,
    RightWindows = 1 << 7,
    CapsLock = 1 << 8,
    NumLock = 1 << 9,

    Shift = LeftShift | RightShift,
    Control = LeftControl | RightControl,
    Alt = LeftAlt | RightAlt,
    Windows = LeftWindows | RightWindows,
}

// Keys by their place on the keyboard, so a layout never moves a key the program reads. Windows' scan codes are set 1,
// with the extended flag for the keys an E0 prefix marks.
public static class TerminalKeys
{
    private const ushort VirtualCancel = 0x03;
    private const ushort VirtualPause = 0x13;
    private const ushort VirtualNumLock = 0x90;

    private static readonly Dictionary<ushort, GhosttyKey> Plain = new()
    {
        [0x01] = Escape, [0x02] = Digit1, [0x03] = Digit2, [0x04] = Digit3, [0x05] = Digit4, [0x06] = Digit5,
        [0x07] = Digit6, [0x08] = Digit7, [0x09] = Digit8, [0x0A] = Digit9, [0x0B] = Digit0, [0x0C] = Minus,
        [0x0D] = Equal, [0x0E] = Backspace, [0x0F] = Tab, [0x10] = Q, [0x11] = W, [0x12] = E, [0x13] = R, [0x14] = T,
        [0x15] = Y, [0x16] = U, [0x17] = I, [0x18] = O, [0x19] = P, [0x1A] = BracketLeft, [0x1B] = BracketRight,
        [0x1C] = Enter, [0x1D] = ControlLeft, [0x1E] = A, [0x1F] = S, [0x20] = D, [0x21] = F, [0x22] = G, [0x23] = H,
        [0x24] = J, [0x25] = K, [0x26] = L, [0x27] = Semicolon, [0x28] = Quote, [0x29] = Backquote,
        [0x2A] = ShiftLeft, [0x2B] = Backslash, [0x2C] = Z, [0x2D] = X, [0x2E] = C, [0x2F] = V, [0x30] = B,
        [0x31] = N, [0x32] = M, [0x33] = Comma, [0x34] = Period, [0x35] = Slash, [0x36] = ShiftRight,
        [0x37] = NumpadMultiply, [0x38] = AltLeft, [0x39] = Space, [0x3A] = CapsLock, [0x3B] = F1, [0x3C] = F2,
        [0x3D] = F3, [0x3E] = F4, [0x3F] = F5, [0x40] = F6, [0x41] = F7, [0x42] = F8, [0x43] = F9, [0x44] = F10,
        [0x45] = NumLock, [0x46] = ScrollLock, [0x47] = Numpad7, [0x48] = Numpad8, [0x49] = Numpad9,
        [0x4A] = NumpadSubtract, [0x4B] = Numpad4, [0x4C] = Numpad5, [0x4D] = Numpad6, [0x4E] = NumpadAdd,
        [0x4F] = Numpad1, [0x50] = Numpad2, [0x51] = Numpad3, [0x52] = Numpad0, [0x53] = NumpadDecimal,
        [0x56] = IntlBackslash, [0x57] = F11, [0x58] = F12, [0x59] = NumpadEqual, [0x64] = F13, [0x65] = F14,
        [0x66] = F15, [0x67] = F16, [0x68] = F17, [0x69] = F18, [0x6A] = F19, [0x6B] = F20, [0x6C] = F21,
        [0x6D] = F22, [0x6E] = F23, [0x76] = F24, [0x70] = KanaMode, [0x73] = IntlRo, [0x79] = GhosttyKey.Convert,
        [0x7B] = NonConvert, [0x7D] = IntlYen, [0x7E] = NumpadComma,
    };

    private static readonly Dictionary<ushort, GhosttyKey> Extended = new()
    {
        [0x1C] = NumpadEnter, [0x1D] = ControlRight, [0x35] = NumpadDivide, [0x37] = PrintScreen, [0x38] = AltRight,
        [0x47] = Home, [0x48] = ArrowUp, [0x49] = PageUp, [0x4B] = ArrowLeft, [0x4D] = ArrowRight, [0x4F] = End,
        [0x50] = ArrowDown, [0x51] = PageDown, [0x52] = Insert, [0x53] = Delete, [0x5B] = MetaLeft,
        [0x5C] = MetaRight, [0x5D] = ContextMenu,
    };

    public static GhosttyKey KeyOf(ushort scanCode, bool extended, ushort virtualKey = 0)
    {
        // NumLock reports 0x45 with the extended flag and Pause without it, the other way round from what they are.
        if (virtualKey == VirtualNumLock)
        {
            return NumLock;
        }

        if (virtualKey is VirtualPause or VirtualCancel)
        {
            return Pause;
        }

        return (extended ? Extended : Plain).TryGetValue(scanCode, out var key) ? key : Unidentified;
    }

    // tablepro_terminal::Mods: 1 Shift, 2 Ctrl, 4 Alt, 8 Super, 16 Caps Lock, 32 Num Lock, then 64, 128, 256 and 512
    // when the right-hand Shift, Ctrl, Alt or Super is the one held.
    public static ushort Bits(KeyModifiers held)
    {
        var bits = Side(held, KeyModifiers.LeftShift, KeyModifiers.RightShift, 1, 64)
            | Side(held, KeyModifiers.LeftControl, KeyModifiers.RightControl, 2, 128)
            | Side(held, KeyModifiers.LeftAlt, KeyModifiers.RightAlt, 4, 256)
            | Side(held, KeyModifiers.LeftWindows, KeyModifiers.RightWindows, 8, 512)
            | (held.HasFlag(KeyModifiers.CapsLock) ? 16 : 0)
            | (held.HasFlag(KeyModifiers.NumLock) ? 32 : 0);
        return (ushort)bits;
    }

    // AltGr is Windows' left Ctrl with the right Alt, which a layout spends on the character it gives.
    public static bool IsAltGr(KeyModifiers held) =>
        held.HasFlag(KeyModifiers.LeftControl) && held.HasFlag(KeyModifiers.RightAlt);

    private static int Side(KeyModifiers held, KeyModifiers left, KeyModifiers right, int bit, int rightBit)
    {
        if ((held & right) != 0)
        {
            return bit | rightBit;
        }

        return (held & left) != 0 ? bit : 0;
    }
}
