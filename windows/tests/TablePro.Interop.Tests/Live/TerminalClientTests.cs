namespace TablePro.Interop.Tests.Live;

// A connection's own client in a terminal, on the live server and the psql the runner has (core ADR 0133).
public sealed class TerminalClientTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-terminal-live-").FullName;
    private TableProCore? _core;

    private TableProCore Core => _core ??= TableProCore.Create(new HostConfiguration("live-test", _directory), new MemorySecretStore());

    public void Dispose()
    {
        _core?.Dispose();
        Directory.Delete(_directory, recursive: true);
    }

    [Fact]
    public async Task PsqlLogsInWithTheSavedPasswordAndLeavesNoLoginFileBehind()
    {
        var server = LiveServer.Require("POSTGRES");
        var cancellationToken = TestContext.Current.CancellationToken;
        var saved = await Core.Library.SaveAsync(
            new SavedConnection(
                null, "PostgreSQL", "postgres", LiveServer.Host, server.Port, "tablepro", server.UserName,
                new TlsSettings(TlsMode.Prefer)),
            server.Secrets);
        await using var session = await Core.ConnectAsync(saved.Id!.Value, cancellationToken: cancellationToken);
        var offer = session.TerminalClient;
        Assert.NotNull(offer);
        Assert.Equal(TerminalClientEngine.Postgres, offer.Engine);
        var found = Assert.IsType<TerminalToolLookup.Found>(await TerminalClients.LocateAsync(offer));
        // The core makes the root with a DACL for this account alone, so it is named, not made, here.
        var root = Path.Combine(_directory, "credentials");

        using var probe = await TerminalProbe.OpenAsync(wake => session.OpenClientTerminalAsync(
            new TerminalClientOpen(TerminalProbe.Options(), found.Path, root, Confirmed: false), wake, cancellationToken));
        probe.Type("SELECT 40 + 2 AS answer;\r");

        Assert.True(
            await probe.ShowsAsync(text => TerminalProbe.Lines(text).Any(line => line.Trim() == "42")),
            probe.Screen());
        Assert.NotEmpty(Directory.EnumerateFileSystemEntries(root));
        probe.Type("\\q\r");
        Assert.NotNull(await probe.ExitAsync());
        var deadline = DateTime.UtcNow + TerminalProbe.Wait;
        while (Directory.EnumerateFileSystemEntries(root).Any() && DateTime.UtcNow < deadline)
        {
            await Task.Delay(100, cancellationToken);
        }

        Assert.Empty(Directory.EnumerateFileSystemEntries(root));
    }
}
