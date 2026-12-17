using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.Interop;

namespace TablePro.App.Services;

// What a client tab opens with once each check before the keyring passed: the tool found, the user's yes where Safe Mode
// asks, and the file it runs in place of its prompt.
internal sealed record ClientLaunch(TerminalClientOffer Offer, string ToolPath, string Client, bool Confirmed, TerminalScript? Script);

// What a tab with a shell on the connection's SSH server opens with (core ADR 0144).
internal sealed record SshShellLaunch(string Host, bool Confirmed);

// The checks before a client opens, cheapest first and each before the keyring (core ADR 0133): the offer, Safe Mode's
// refusal, the route, the tool on this PC and the user's yes. A refusal is said in a dialog that names the client.
internal static class TerminalLaunch
{
    // Older than any client still starting could have written (core ADR 0133, credential folders).
    private static readonly TimeSpan StaleAfter = TimeSpan.FromMinutes(1);

    private static int s_swept;

    // Under the app's data folder, LocalState's real path when packaged, which the account alone can open and a
    // client outside the package reads as it is.
    public static string CredentialRoot { get; } = Path.Combine(AppStorage.DataFolder, "terminal-credentials");

    // Every client the launch may find, since it opens the first one installed: "mariadb or mysql".
    public static string ClientName(TerminalClientOffer offer)
    {
        ArgumentNullException.ThrowIfNull(offer);
        return offer.Names.Count switch
        {
            0 => string.Empty,
            1 => offer.Names[0],
            _ => Strings.Format("TerminalClientOr", Strings.List(offer.Names.Take(offer.Names.Count - 1)), offer.Names[^1]),
        };
    }

    // Null when it should not open: refused, not found, or the user said no; each said in a dialog over owner.
    public static async Task<ClientLaunch?> PrepareAsync(
        DatabaseSession session,
        FrameworkElement owner,
        string? only = null,
        TerminalScript? script = null)
    {
        if (session.TerminalClient is not { } offer || (script is not null && !offer.RunsFiles))
        {
            await ShowRefusalAsync(owner, string.Empty, Strings.Get("TerminalNoClient")).ConfigureAwait(true);
            return null;
        }

        var name = only ?? ClientName(offer);
        if (offer.Gate is TerminalClientGate.Refuse)
        {
            await ShowRefusalAsync(owner, name, Strings.Get("Error_terminal_read_only_connection")).ConfigureAwait(true);
            return null;
        }

        // A route the core holds no relay for here; an SSH tunnel's client dials one of its own (core ADR 0143).
        if (offer.Route != TerminalRoute.Direct && !offer.Relayed)
        {
            await ShowRefusalAsync(owner, name, Strings.Get("TerminalRouteRelay")).ConfigureAwait(true);
            return null;
        }

        var lookup = await TerminalClients.LocateAsync(only is null ? offer : offer with { Names = [only] }).ConfigureAwait(true);
        if (lookup is not TerminalToolLookup.Found found)
        {
            var searched = lookup is TerminalToolLookup.NotFound { Searched.Count: > 0 } missing
                ? Strings.Format("TerminalClientSearched", Strings.List(missing.Searched))
                : string.Empty;
            await ShowRefusalAsync(owner, name, Strings.Sentences(Strings.Format("TerminalClientNotFound", name), searched))
                .ConfigureAwait(true);
            return null;
        }

        var confirmed = false;
        if (offer.Gate is TerminalClientGate.Confirm)
        {
            if (!await ConfirmAsync(owner, found.Name, script is not null).ConfigureAwait(true))
            {
                return null;
            }

            confirmed = true;
        }

        return new ClientLaunch(offer, found.Path, found.Name, confirmed, script);
    }

    // Null when the shell should not open: refused, or the user said no.
    public static async Task<SshShellLaunch?> PrepareSshShellAsync(DatabaseSession session, FrameworkElement owner)
    {
        ArgumentNullException.ThrowIfNull(session);
        if (session.TerminalSshShell is not { } offer)
        {
            await ShowMessageAsync(owner, Strings.Get("TerminalSshShellCannotOpenAny"), Strings.Get("Error_ssh_shell_no_tunnel"))
                .ConfigureAwait(true);
            return null;
        }

        if (offer.Gate is TerminalClientGate.Refuse)
        {
            await ShowMessageAsync(
                    owner,
                    Strings.Format("TerminalSshShellCannotOpen", offer.Destination),
                    Strings.Get("TerminalSshShellReadOnly"))
                .ConfigureAwait(true);
            return null;
        }

        var confirmed = offer.Gate is TerminalClientGate.Confirm;
        if (confirmed
            && !await AskAsync(
                    owner,
                    Strings.Format("TerminalSshShellConfirmTitle", offer.Destination),
                    Strings.Get("TerminalSshShellConfirmMessage"),
                    Strings.Get("TerminalSshShellConfirmButton"))
                .ConfigureAwait(true))
        {
            return null;
        }

        return new SshShellLaunch(offer.Destination, confirmed);
    }

    // The folder for the clients' login files, swept once of what a stopped app left. The core makes it, with a DACL
    // for this account alone, and refuses one made with the folders' inherited entries, so the app never creates it.
    public static async Task<string> PrepareCredentialRootAsync()
    {
        if (Directory.Exists(CredentialRoot) && Interlocked.Exchange(ref s_swept, 1) == 0)
        {
            try
            {
                await TerminalClients.SweepCredentialsAsync(CredentialRoot, StaleAfter).ConfigureAwait(true);
            }
            catch (TableProException)
            {
                // A folder left behind is retried at the next launch; nothing reads it.
            }
        }

        return CredentialRoot;
    }

    // At launch, only when an earlier run left the folder, so a PC that never opened a client gets none.
    public static async Task SweepAtLaunchAsync()
    {
        if (!Directory.Exists(CredentialRoot))
        {
            return;
        }

        try
        {
            await TerminalClients.SweepCredentialsAsync(CredentialRoot, StaleAfter).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // As above: the next launch tries again.
        }
    }

    // A failure's words, with the TLS mode it names; the dialog's or the pane's title names the client.
    public static string FailureText(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        var text = Strings.Error(error);
        return error.Terminal?.TlsMode is { } mode
            ? Strings.Sentences(text, Strings.Format("TerminalTlsMode", Strings.Get("TlsMode_" + mode)))
            : text;
    }

    private static Task<bool> ConfirmAsync(FrameworkElement owner, string client, bool runsFile) => runsFile
        ? AskAsync(
            owner,
            Strings.Format("TerminalRunFileTitle", client),
            Strings.Format("TerminalRunFileMessage", client),
            Strings.Get("TerminalRunFileButton"))
        : AskAsync(
            owner,
            Strings.Format("TerminalConfirmTitle", client),
            Strings.Format("TerminalConfirmMessage", client),
            Strings.Format("TerminalConfirmButton", client));

    private static async Task<bool> AskAsync(FrameworkElement owner, string title, string message, string open)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = owner.XamlRoot,
            RequestedTheme = owner.ActualTheme,
            Title = title,
            Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = open,
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    private static Task ShowRefusalAsync(FrameworkElement owner, string client, string message) => ShowMessageAsync(
        owner,
        client.Length == 0 ? Strings.Get("TerminalCannotOpenAny") : Strings.Format("TerminalCannotOpen", client),
        message);

    private static async Task ShowMessageAsync(FrameworkElement owner, string title, string message)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = owner.XamlRoot,
            RequestedTheme = owner.ActualTheme,
            Title = title,
            Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
    }
}
