using System.Text;

namespace TablePro.Terminal.Model;

public enum KeyTiming
{
    // Sent from KeyDown: a key that makes no text, or makes it with Ctrl or Alt.
    Now,

    // Held until CharacterReceived brings the character Windows made, so a dead key's or AltGr's result is the one sent.
    WithCharacter,

    // A dead key: Windows waits for the next key to make its character.
    Composing,
}

// What the layout says a key makes, read with ToUnicodeEx before Windows translates it.
public static class KeyText
{
    // layoutText is null for a key that makes no character; dead is true when it starts a composition.
    public static KeyTiming When(string? layoutText, bool dead, KeyModifiers held)
    {
        if (dead)
        {
            return KeyTiming.Composing;
        }

        if (string.IsNullOrEmpty(layoutText) || IsControl(layoutText))
        {
            return KeyTiming.Now;
        }

        var altGr = TerminalKeys.IsAltGr(held);
        var control = (held & KeyModifiers.Control) != 0 && !altGr;
        var alt = (held & KeyModifiers.Alt) != 0 && !altGr;
        return control || alt ? KeyTiming.Now : KeyTiming.WithCharacter;
    }

    // The modifiers the layout spent on the text, which the encoder must not send again: Shift when it changed the
    // character, and both halves of AltGr.
    public static ushort Consumed(KeyModifiers held, string? text, string? unshifted)
    {
        var spent = KeyModifiers.None;
        if ((held & KeyModifiers.Shift) != 0 && text is not null && !string.Equals(text, unshifted, StringComparison.Ordinal))
        {
            spent |= held & KeyModifiers.Shift;
        }

        if (TerminalKeys.IsAltGr(held) && text is not null)
        {
            spent |= held & (KeyModifiers.Control | KeyModifiers.Alt);
        }

        return TerminalKeys.Bits(spent);
    }

    // A C0 control or DEL, which the key's own code says better than its character.
    public static bool IsControl(string text) => text.Length == 1 && (text[0] < 0x20 || text[0] == 0x7F);

    // The first Unicode scalar of the text, for the key's unshifted value.
    public static int? Scalar(string? text) =>
        string.IsNullOrEmpty(text) || IsControl(text) || !Rune.TryGetRuneAt(text, 0, out var rune) ? null : rune.Value;
}
