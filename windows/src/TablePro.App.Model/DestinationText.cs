using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

// Scheme, host, port and path, as the macOS app's ConnectionDestinationText names a destination: a URL's userinfo, query
// and fragment carry passwords and tokens. Only the words change; an approval still binds to the whole value.
public static class DestinationText
{
    public static string Shown(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var trimmed = value.Trim();
        if (IsLocalPath(trimmed))
        {
            return trimmed;
        }

        // An authority starts the value or follows a //, so each URL of a list loses its userinfo.
        var named = string.Join("//", trimmed.Split("//").Select(WithoutUserInfo));
        var end = named.AsSpan().IndexOfAny('?', '#');
        return end < 0 ? named : named[..end];
    }

    // The server and database a team row's question names, with no user name: the file a file engine opens, else
    // host, port and database.
    public static string Connection(SavedConnection connection, bool isFileEngine)
    {
        ArgumentNullException.ThrowIfNull(connection);
        var database = Shown(connection.Database);
        if (isFileEngine)
        {
            return database;
        }

        var host = Shown(connection.Host);
        var server = connection.Port > 0 ? host + ":" + connection.Port.ToString(CultureInfo.InvariantCulture) : host;
        return database.Length == 0 ? server : server + "/" + database;
    }

    // From the root, the home folder, a drive or a share. //host is a URL without its scheme.
    private static bool IsLocalPath(string text)
    {
        if (text.StartsWith('/'))
        {
            return !text.StartsWith("//", StringComparison.Ordinal);
        }

        return text.StartsWith('~') || text.StartsWith('\\')
            || (text.Length >= 3 && char.IsAsciiLetter(text[0]) && text[1] == ':' && text[2] is '\\' or '/');
    }

    // The authority ends at a /, or a \ as WHATWG reads one, and its userinfo at the last @ before the query.
    private static string WithoutUserInfo(string segment)
    {
        var regionEnd = segment.AsSpan().IndexOfAny('/', '\\');
        var region = regionEnd < 0 ? segment : segment[..regionEnd];
        var lastAt = region.LastIndexOf('@');
        if (lastAt < 0)
        {
            return segment;
        }

        var authorityEnd = region.AsSpan().IndexOfAny('?', '#');
        var authority = authorityEnd < 0 ? region : region[..authorityEnd];
        var at = authority.LastIndexOf('@');
        if (at < 0)
        {
            // An @ in the query leaves the host before it, the one a parser dials. A password with a bare ? or # leaves
            // no host before it, so nothing before the last @ shows.
            if (IsDialable(authority))
            {
                return segment;
            }

            at = lastAt;
        }

        return segment[(at + 1)..];
    }

    // A host, with a port of digits when it names one, as a URL parser takes an authority.
    private static bool IsDialable(string authority)
    {
        if (authority.StartsWith('[') && authority.IndexOf(']', StringComparison.Ordinal) is var close and >= 0)
        {
            var tail = authority[(close + 1)..];
            return tail.Length == 0 || (tail[0] == ':' && tail[1..].All(char.IsAsciiDigit));
        }

        var colon = authority.LastIndexOf(':');
        return colon < 0
            ? authority.Length > 0
            : colon > 0 && authority[(colon + 1)..].All(char.IsAsciiDigit);
    }
}
