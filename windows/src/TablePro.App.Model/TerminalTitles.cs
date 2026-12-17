using System.Globalization;

namespace TablePro.App.Model;

// A shell on an SSH server is named for that server first, so a title the server sets cannot pass its tab off as one of
// this PC.
public static class TerminalTitles
{
    public static string Of(string programTitle, string client, string? server, string terminal, string serverAndTitle) =>
        server switch
        {
            not null when programTitle.Length > 0 =>
                string.Format(CultureInfo.CurrentCulture, serverAndTitle, server, programTitle),
            not null => server,
            _ when programTitle.Length > 0 => programTitle,
            _ when client.Length > 0 => client,
            _ => terminal,
        };
}
