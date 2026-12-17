using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A shell on the SSH server of the connection's tunnel (core ADR 0144). Destination is user@host.
public sealed record TerminalSshShellOffer(string Destination, TerminalClientGate Gate);

public sealed partial class DatabaseSession
{
    // Null when the connection goes through no SSH tunnel, or is closed. Reads no secret and asks no server.
    public TerminalSshShellOffer? TerminalSshShell =>
        CoreCall.Run(_session.TerminalSshShell) is { } offer
            ? new TerminalSshShellOffer(offer.Destination, Mapping.TerminalGate(offer.Gate))
            : null;

    // Refused at Read-Only, and at Confirm unless confirmed. It opens on the SSH session the connection already has, so
    // nothing logs in again; closing the session ends it. A token cancelled before the shell starts throws
    // OperationCanceledException; one cancelled after that returns the started terminal, which the caller closes.
    public async Task<TerminalSession> OpenSshShellAsync(
        TerminalOptions options,
        bool confirmed,
        Action eventsPending,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(options);
        ArgumentNullException.ThrowIfNull(eventsPending);
        var request = new Native.TerminalSshShellOpen(
            Mapping.TerminalSize(options.Size),
            checked((uint)options.ScrollbackLines),
            Mapping.TerminalTheme(options.Theme),
            Native.TerminalOptionAsAlt.Off,
            confirmed);
        var listener = TerminalSession.Listener(eventsPending);
        var session = await CoreCall.RunAsync(
                token => _session.OpenSshShellTerminal(request, listener, token),
                cancellationToken)
            .ConfigureAwait(false);
        return new TerminalSession(session);
    }
}
