using System.Globalization;
using System.Text;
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

    // A file engine's database: a path stays as typed, even with a # or @ in its name, while MotherDuck's md: and a URL
    // name a server and carry a token in the query.
    // Trimmed only to tell a remote value: a file is named exactly as the engine opens it.
    public static string ShownFile(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var trimmed = value.Trim();
        var remote = trimmed.Contains("://", StringComparison.Ordinal) || trimmed.StartsWith("md:", StringComparison.OrdinalIgnoreCase);
        return remote ? ShownHost(trimmed) : value;
    }

    // Letters of two alphabets can look alike, so a server named outside ASCII also shows the name it is looked up by.
    public static string ShownHost(string value)
    {
        var shown = Shown(value);
        if (IsLocalPath(shown))
        {
            return shown;
        }

        var names = shown.Split("//")
            .SelectMany(part => part.Split('/')[0].Split([',', '\\', '@']))
            .Select(host => host.Split(':')[0])
            .Where(host => host is not "…" && !Ascii.IsValid(host))
            .Select(LookedUp)
            .ToList();
        return names.Count == 0 ? shown : shown + " (" + string.Join(", ", names) + ")";
    }

    // A server's database, which only a URL names a server in.
    public static string ShownDatabase(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return value.Contains("://", StringComparison.Ordinal) ? ShownHost(value) : Shown(value);
    }

    // Whether the text a value shows as leaves a part of it out.
    public static bool LeavesOut(string value, string shown)
    {
        ArgumentNullException.ThrowIfNull(shown);
        return !shown.StartsWith(value, StringComparison.Ordinal);
    }

    private static string LookedUp(string host)
    {
        try
        {
            return new IdnMapping().GetAscii(host);
        }
        catch (ArgumentException)
        {
            return string.Concat(host.EnumerateRunes().Select(rune => rune.IsAscii
                ? rune.ToString()
                : string.Create(CultureInfo.InvariantCulture, $"<U+{rune.Value:X4}>")));
        }
    }

    // A driver's field, which goes by its id: one named a path is a file, one the core's field trust calls a destination
    // or that holds a URL is a server, and any other reads as typed.
    public static string ShownField(string? id, string value, Func<string, bool> namesDestination)
    {
        ArgumentNullException.ThrowIfNull(value);
        ArgumentNullException.ThrowIfNull(namesDestination);
        if (id?.EndsWith("Path", StringComparison.Ordinal) == true)
        {
            return ShownFile(value);
        }

        return (id is not null && namesDestination(id)) || value.Contains("://", StringComparison.Ordinal)
            ? ShownHost(value)
            : value;
    }

    // The server and database a team row's question names, with no user name: the file a file engine opens, else
    // host, port and database.
    public static string Connection(SavedConnection connection, bool isFileEngine)
    {
        ArgumentNullException.ThrowIfNull(connection);
        if (isFileEngine)
        {
            return ShownFile(connection.Database);
        }

        var host = Shown(connection.Host);
        var server = connection.Port > 0 ? host + ":" + connection.Port.ToString(CultureInfo.InvariantCulture) : host;
        var database = Shown(connection.Database);
        return database.Length == 0 ? server : server + "/" + database;
    }

    // Tells one destination from another where the text a question shows leaves parts out. Never shown.
    public static string Key(SavedConnection connection)
    {
        ArgumentNullException.ThrowIfNull(connection);
        var ssh = connection.Ssh;
        IEnumerable<string?> parts =
        [
            connection.EngineId, connection.Host, connection.Port.ToString(CultureInfo.InvariantCulture), connection.Database,
            ssh?.Host, ssh?.Port?.ToString(CultureInfo.InvariantCulture), .. ssh?.JumpHosts ?? [],
        ];
        return string.Join('\n', parts);
    }

    // The SSH server a tunnel goes through, with its port when the connection sets one.
    public static string Ssh(SshSettings ssh)
    {
        ArgumentNullException.ThrowIfNull(ssh);
        var host = Shown(ssh.Host);
        return ssh.Port is { } port ? host + ":" + port.ToString(CultureInfo.InvariantCulture) : host;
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

    // The userinfo ends at the last @ before the path, as Foundation and libmongoc read it, so a password with a \ stays
    // hidden. An @ after a ? or # sits in the query when the host before it is one a parser dials.
    private static string WithoutUserInfo(string segment)
    {
        var regionEnd = segment.IndexOf('/', StringComparison.Ordinal);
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
            if (IsDialable(authority))
            {
                return segment;
            }

            at = lastAt;
        }

        var rest = segment[(at + 1)..];
        // A WHATWG parser ends the host at a \, so the host it would dial stays in sight, its own userinfo dropped. One
        // with a port could as well be a user and a password, so it stays hidden.
        var dropped = segment[..at];
        var slash = dropped.IndexOf('\\', StringComparison.Ordinal);
        if (slash < 0)
        {
            return rest;
        }

        var before = dropped[..slash];
        var host = before[(before.LastIndexOf('@') + 1)..];
        if (!IsDialable(host) || NamesPort(host))
        {
            return rest;
        }

        return host + "\\" + (slash + 1 < dropped.Length ? "…" : string.Empty) + "@" + rest;
    }

    private static bool NamesPort(string authority)
    {
        var afterAddress = authority.StartsWith('[') && authority.IndexOf(']', StringComparison.Ordinal) is var close and >= 0
            ? authority[close..]
            : authority;
        return afterAddress.Contains(':', StringComparison.Ordinal);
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
