namespace TablePro.App.Model;

// A program's notification as Windows shows it: the tab's title, then the message's own title and its text.
public static class TerminalNotice
{
    // Windows refuses a notification past 5 KB of XML, in which one character can take six.
    private const int TitleLimit = 100;
    private const int BodyLimit = 400;

    public static string Heading(string tabTitle) => Cut(tabTitle, TitleLimit);

    public static IReadOnlyList<string> Lines(string title, string body) =>
        [.. new[] { Cut(title, TitleLimit), Cut(body, BodyLimit) }.Where(line => line.Length > 0)];

    private static string Cut(string text, int limit)
    {
        ArgumentNullException.ThrowIfNull(text);
        var trimmed = text.Trim();
        if (trimmed.Length <= limit)
        {
            return trimmed;
        }

        // Never half of a pair.
        var kept = char.IsHighSurrogate(trimmed[limit - 1]) ? limit - 1 : limit;
        return string.Concat(trimmed.AsSpan(0, kept), "…");
    }
}
