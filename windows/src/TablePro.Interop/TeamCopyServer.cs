namespace TablePro.Interop;

// The server a connection made from a team's copy opens here and how it signs in, which can differ from the copy's own
// host, port, encryption mode and user name (core ADR 0168). UserName is empty when it signs in without one. With
// DnsSeedList the host is looked up for the servers' names and Port isn't used. RefusedSignIn is the code of the error
// a connect ends with, where no driver here has the sign-in the copy asks for.
public sealed record TeamCopyServer(
    string Host,
    int Port,
    TlsMode Tls,
    string UserName,
    bool DnsSeedList = false,
    string? RefusedSignIn = null);
