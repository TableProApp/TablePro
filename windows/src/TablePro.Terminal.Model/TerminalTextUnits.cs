using System.Globalization;

namespace TablePro.Terminal.Model;

// Character and word stops in the screen's text for UI Automation: a character is a grapheme, so a surrogate pair or
// a combining mark is one, and a word starts where a letter or digit follows anything else.
public static class TerminalTextUnits
{
    public static int NextCharacter(string text, int position)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (position >= text.Length)
        {
            return text.Length;
        }

        return position + StringInfo.GetNextTextElementLength(text, Math.Max(0, position));
    }

    public static int PreviousCharacter(string text, int position)
    {
        ArgumentNullException.ThrowIfNull(text);
        var previous = 0;
        var at = 0;
        while (at < Math.Min(position, text.Length))
        {
            previous = at;
            at += StringInfo.GetNextTextElementLength(text, at);
        }

        return previous;
    }

    public static int NextWord(string text, int position)
    {
        ArgumentNullException.ThrowIfNull(text);
        var at = Math.Clamp(position, 0, text.Length);
        while (at < text.Length && IsWord(text[at]))
        {
            at++;
        }

        while (at < text.Length && !IsWord(text[at]))
        {
            at++;
        }

        return at;
    }

    public static int PreviousWord(string text, int position)
    {
        ArgumentNullException.ThrowIfNull(text);
        var at = Math.Clamp(position, 0, text.Length);
        while (at > 0 && !IsWord(text[at - 1]))
        {
            at--;
        }

        while (at > 0 && IsWord(text[at - 1]))
        {
            at--;
        }

        return at;
    }

    private static bool IsWord(char character) =>
        char.IsLetterOrDigit(character) || char.IsSurrogate(character) || character == '_'
        || CharUnicodeInfo.GetUnicodeCategory(character) is UnicodeCategory.NonSpacingMark or UnicodeCategory.SpacingCombiningMark;
}
