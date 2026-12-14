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

    // From the line's start, a boundary of every grapheme, so a step costs a line and never the whole screen.
    public static int PreviousCharacter(string text, int position)
    {
        ArgumentNullException.ThrowIfNull(text);
        var end = Math.Min(position, text.Length);
        if (end <= 0)
        {
            return 0;
        }

        var previous = text.LastIndexOf('\n', end - 1);
        previous = previous < 0 ? 0 : previous == end - 1 ? previous : previous + 1;
        var at = previous;
        while (at < end)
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
