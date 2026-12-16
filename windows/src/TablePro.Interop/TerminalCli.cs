using System.Globalization;
using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum TerminalClientEngine
{
    Postgres,
    MySql,
    MariaDb,
    Sqlite,
    Redis,
    MongoDb,
    ClickHouse,
    SqlServer,

    // No core driver serves Oracle, so a Windows session never offers it.
    Oracle,
}

public enum TerminalRoute
{
    Direct,
    SshTunnel,
    Socks,
    CloudSql,
    Cloudflare,
    TunnelCommand,
    RemoteFile,
}

// What Safe Mode does with a client, which can write anything: run it, ask once, or refuse it.
public abstract record TerminalClientGate
{
    private TerminalClientGate()
    {
    }

    public sealed record Run : TerminalClientGate
    {
        public static Run Instance { get; } = new();
    }

    // AsksForProof: the level wants the user's proof, not only a yes.
    public sealed record Confirm(bool AsksForProof) : TerminalClientGate;

    public sealed record Refuse : TerminalClientGate
    {
        public static Refuse Instance { get; } = new();
    }
}

public enum TerminalField
{
    Host,
    User,
    Database,
    Password,
    ServerName,
    CaFile,
    ClientCert,
    ClientKey,
    RootsFile,
    CredentialFolder,
}

public enum TerminalClientName
{
    Psql,
    MySql,
    MariaDb,

    // A mysql-family client whose --version named neither family.
    MySqlUnidentified,
    RedisCli,
    Sqlite3,
    Mongosh,
    ClickHouseClient,
    Sqlcmd,

    // An ODBC sqlcmd before 18, a Go one before 1.9, or one that named no version.
    SqlcmdUnidentified,
    Sqlplus,
}

// What a cli.* or terminal.* refusal names: the field at fault, the client, a byte limit and a TLS mode.
public sealed record TerminalFailure(TerminalField? Field, TerminalClientName? Client, long? LimitBytes, TlsMode? TlsMode);

// The session's own client as the core offers it now: the names to look for, first choice first, the route and the
// gate at the session's Safe Mode level.
public sealed record TerminalClientOffer(
    TerminalClientEngine Engine,
    IReadOnlyList<string> Names,
    TerminalRoute Route,
    TerminalClientGate Gate)
{
    // Whether the client takes a TerminalScript.
    public bool RunsFiles { get; init; }

    internal Native.ToolFamilyKind Family { get; init; }

    // The client dials a relay the core holds for it in place of the route, so the route opens it (core ADR 0143).
    public bool Relayed { get; init; }
}

// SQL the client runs from a file in its credential folder, then exits (core ADR 0145). Database is the tab's own, null
// for the connection's.
public sealed record TerminalScript(string Sql, string? Database)
{
    // A log that prints the record, or one that holds it, keeps the SQL out.
    public override string ToString() => string.Create(
        CultureInfo.InvariantCulture,
        $"{nameof(TerminalScript)} {{ Length = {Sql.Length}, Database = {Database} }}");
}

// The client's path, or the folders searched when none was found.
public abstract record TerminalToolLookup
{
    private TerminalToolLookup()
    {
    }

    public sealed record Found(string Path, string Name) : TerminalToolLookup;

    public sealed record NotFound(IReadOnlyList<string> Searched) : TerminalToolLookup;
}

// ToolPath is the absolute path TerminalClients.LocateAsync found. CredentialRoot is an absolute folder only this
// account can open, which holds one folder per running client. Confirmed is the user's yes to a Confirm gate.
public sealed record TerminalClientOpen(TerminalOptions Options, string ToolPath, string CredentialRoot, bool Confirmed)
{
    // Null opens the client's prompt.
    public TerminalScript? Script { get; init; }
}

public static class TerminalClients
{
    // Looks on PATH, then in each installer's folders (core ADR 0133).
    public static async Task<TerminalToolLookup> LocateAsync(TerminalClientOffer offer)
    {
        ArgumentNullException.ThrowIfNull(offer);
        var lookup = await CoreCall.RunAsync(() => Native.CoreMethods.LocateTool([.. offer.Names], offer.Family, null))
            .ConfigureAwait(false);
        return lookup switch
        {
            Native.ToolLookup.Found found => new TerminalToolLookup.Found(found.Tool.Path, found.Tool.Name),
            Native.ToolLookup.NotFound missing => new TerminalToolLookup.NotFound([.. missing.Searched]),
            _ => new TerminalToolLookup.NotFound([]),
        };
    }

    // Removes the credential folders a stopped app left under root; one younger than minimumAge may still be starting.
    public static async Task<int> SweepCredentialsAsync(string root, TimeSpan minimumAge)
    {
        ArgumentException.ThrowIfNullOrEmpty(root);
        var age = (ulong)Math.Max(0, minimumAge.TotalMilliseconds);
        var removed = await CoreCall.RunAsync(() => Native.CoreMethods.TerminalSweepCredentials(root, age)).ConfigureAwait(false);
        return (int)Math.Min(removed, int.MaxValue);
    }
}

public sealed partial class DatabaseSession
{
    // Null when the engine has no client the terminal opens, the session is closed, or each client's plan refuses the
    // target. Reads no secret, so a menu can ask it.
    public TerminalClientOffer? TerminalClient =>
        CoreCall.Run(_session.TerminalClient) is { } offer ? Mapping.TerminalOffer(offer) : null;

    // Refused at Read-Only, and at Confirm unless Confirmed, before the keyring is read. The client gets the secret the
    // keyring holds for the connection, else none. A token cancelled before the client starts throws
    // OperationCanceledException; one cancelled after that returns the started terminal, which the caller closes.
    public async Task<TerminalSession> OpenClientTerminalAsync(
        TerminalClientOpen open,
        Action eventsPending,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(open);
        ArgumentNullException.ThrowIfNull(eventsPending);
        var options = open.Options;
        var request = new Native.TerminalCliOpen(
            Mapping.TerminalSize(options.Size),
            checked((uint)options.ScrollbackLines),
            Mapping.TerminalTheme(options.Theme),
            Native.TerminalOptionAsAlt.Off,
            options.WorkingDirectory,
            Mapping.TerminalEnvironment(options.Environment),
            [.. options.RemovedVariables],
            options.AppVersion,
            open.ToolPath,
            open.CredentialRoot,
            open.Confirmed,
            Mapping.TerminalScript(open.Script));
        var listener = TerminalSession.Listener(eventsPending);
        var session = await CoreCall.RunAsync(
                token => _session.OpenCliTerminal(request, listener, token),
                cancellationToken)
            .ConfigureAwait(false);
        return new TerminalSession(session);
    }
}
