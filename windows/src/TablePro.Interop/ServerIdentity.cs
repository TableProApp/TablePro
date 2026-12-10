namespace TablePro.Interop;

// The server a session reached, as a person reads it: the product and its release, null where the server did not say,
// and the full report only when it says more than the release.
public sealed record ServerIdentity(string Product, string? Version, string? Report, ServerKind Kind);

public enum ServerKind
{
    Server,

    // The engine runs in this process, as SQLite and a DuckDB file do, so the version is the library's.
    Library,
}
