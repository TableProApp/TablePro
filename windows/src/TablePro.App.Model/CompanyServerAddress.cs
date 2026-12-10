using System.Net;

namespace TablePro.App.Model;

// What a person types into Use a company server, as the API origin the core runs discovery on. The core checks it
// again; this only turns "tablepro.example.com" into https://tablepro.example.com and refuses what is not an origin,
// so Continue waits for an address that can be one.
public static class CompanyServerAddress
{
    public static Uri? Parse(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var trimmed = text.Trim();
        // An origin has no user, query or fragment; Uri would accept them and leave them out of the authority.
        if (trimmed.Length == 0 || trimmed.Any(char.IsWhiteSpace) || trimmed.IndexOfAny(['@', '?', '#']) >= 0)
        {
            return null;
        }

        var written = trimmed.Contains("://", StringComparison.Ordinal) ? trimmed : "https://" + trimmed;
        if (!Uri.TryCreate(written, UriKind.Absolute, out var uri)
            || uri.Host.Length == 0
            || uri.AbsolutePath != "/"
            || !Allowed(uri))
        {
            return null;
        }

        return new Uri(uri.GetLeftPart(UriPartial.Authority));
    }

    // Plain http reaches only this computer, as in a development stack.
    private static bool Allowed(Uri uri) => uri.Scheme switch
    {
        "https" => true,
        "http" => IsLoopback(uri),
        _ => false,
    };

    // The hosts the core lets http reach: localhost and RFC 6761's *.localhost, 127.0.0.0/8 and ::1.
    private static bool IsLoopback(Uri uri)
    {
        var host = uri.IdnHost;
        if (host.Equals("localhost", StringComparison.OrdinalIgnoreCase)
            || host.EndsWith(".localhost", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return uri.HostNameType is UriHostNameType.IPv4 or UriHostNameType.IPv6
            && IPAddress.TryParse(uri.DnsSafeHost, out var address)
            && IPAddress.IsLoopback(address);
    }
}
