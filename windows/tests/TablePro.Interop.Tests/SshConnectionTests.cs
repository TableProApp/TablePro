using System.Globalization;
using TablePro.Testing;

namespace TablePro.Interop.Tests;

public sealed class SshConnectionTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-ssh-").FullName;
    private readonly TableProCore _core;

    public SshConnectionTests()
    {
        _core = TableProCore.Create(new HostConfiguration("ssh-test", _directory), new MemorySecretStore());
    }

    [Theory]
    [InlineData(SshAuthMethod.Password)]
    [InlineData(SshAuthMethod.PrivateKey)]
    [InlineData(SshAuthMethod.Agent)]
    public async Task AWindowsSshLoginTestsConnectsAndQueriesPostgres(SshAuthMethod method)
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows SSH and PostgreSQL fixture.");
        var cancel = TestContext.Current.CancellationToken;
        var connection = Connection(method);
        var secrets = Secrets();
        var prompts = new TrustHost();

        await _core.TestConnectionAsync(connection, secrets, prompts, cancel);
        var saved = await _core.Library.SaveAsync(connection, secrets);
        await using var session = await _core.ConnectAsync(saved.Id!.Value, prompter: prompts, cancellationToken: cancel);
        var objects = await session.GetObjectsAsync(ObjectScope.DefaultSchema, cancel);
        Assert.Contains(objects, item => item.Name == "ssh_proof");
        await using var editor = await session.OpenEditorAsync(cancel);
        using var run = editor.Run("SELECT answer FROM ssh_proof", cancellationToken: cancel);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var result = run.GetResultSet(0);
        Assert.NotNull(result);
        Assert.Equal("42", result.GetCellText(0, 0));
    }

    // The client dials a relay of its own, which the core holds through the session's tunnel and which closes a
    // connection from any process outside the client's job; the session's close ends the client (core ADR 0143).
    [Fact]
    public async Task PsqlReachesTheDatabaseThroughTheTunnelAndItsRelayServesNoOtherProcess()
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows SSH and PostgreSQL fixture.");
        var cancel = TestContext.Current.CancellationToken;
        var prompts = new TrustHost();
        var saved = await _core.Library.SaveAsync(Connection(SshAuthMethod.Password), Secrets());
        var session = await _core.ConnectAsync(saved.Id!.Value, prompter: prompts, cancellationToken: cancel);
        var offer = session.TerminalClient;
        Assert.NotNull(offer);
        Assert.Equal((TerminalRoute.SshTunnel, true), (offer.Route, offer.Relayed));
        var found = Assert.IsType<TerminalToolLookup.Found>(await TerminalClients.LocateAsync(offer));
        // The core makes the root with a DACL for this account alone, so it is named, not made, here.
        var root = Path.Combine(_directory, "credentials");

        using var probe = await TerminalProbe.OpenAsync(wake => session.OpenClientTerminalAsync(
            new TerminalClientOpen(TerminalProbe.Options(), found.Path, root, Confirmed: false), wake, cancel));
        probe.Type("SELECT answer FROM ssh_proof;\r");
        Assert.True(
            await probe.ShowsAsync(text => TerminalProbe.Lines(text).Any(line => line.Trim() == "42")),
            probe.Screen());
        probe.Type("\\echo tp-port :PORT\r");
        Assert.True(await probe.ShowsAsync(text => RelayPort(text) is not null), probe.Screen());
        var port = RelayPort(probe.Screen())!.Value;

        Assert.NotEqual(SshTestEnvironment.DatabasePort, port);
        Assert.True(
            await RelayClosesAsync(port, cancel),
            $"the relay on {port} served a process outside the client's job: {probe.Screen()}");
        await session.DisposeAsync();
        Assert.NotNull(await probe.ExitAsync());
    }

    // The shell runs on the SSH session the tunnel logged in, so the one host key question is the connection's own; its
    // exit leaves the connection, and the connection's close ends it (core ADR 0144).
    [Fact]
    public async Task AShellOpensOnTheTunnelsServerAndEndsWithTheConnection()
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows SSH and PostgreSQL fixture.");
        var cancel = TestContext.Current.CancellationToken;
        var saved = await _core.Library.SaveAsync(Connection(SshAuthMethod.Password), Secrets());
        var session = await _core.ConnectAsync(saved.Id!.Value, prompter: new TrustHost(), cancellationToken: cancel);
        var offer = session.TerminalSshShell;
        Assert.NotNull(offer);
        Assert.Contains(SshTestEnvironment.SshUser, offer.Destination, StringComparison.Ordinal);
        Assert.IsType<TerminalClientGate.Run>(offer.Gate);

        using (var probe = await TerminalProbe.OpenAsync(wake =>
                   session.OpenSshShellAsync(TerminalProbe.Options(), confirmed: false, wake, cancel)))
        {
            probe.Type("whoami\r");
            Assert.True(
                await probe.ShowsAsync(text => TerminalProbe.Lines(text).Any(line =>
                    line.TrimEnd().EndsWith("\\" + SshTestEnvironment.SshUser, StringComparison.OrdinalIgnoreCase))),
                probe.Screen());
            Assert.Equal(0, probe.Session.ProcessId);
            probe.Type("exit\r");
            Assert.NotNull(await probe.ExitAsync());
            Assert.False(await probe.Session.ConnectionLostAsync());
        }

        var objects = await session.GetObjectsAsync(ObjectScope.DefaultSchema, cancel);
        Assert.Contains(objects, item => item.Name == "ssh_proof");
        using var left = await TerminalProbe.OpenAsync(wake =>
            session.OpenSshShellAsync(TerminalProbe.Options(), confirmed: false, wake, cancel));
        await session.DisposeAsync();
        Assert.NotNull(await left.ExitAsync());
        Assert.True(await left.Session.ConnectionLostAsync());
    }

    // Read once the prompt follows the line, since a frame can show a line whose digits are still coming.
    private static int? RelayPort(string screen)
    {
        var lines = TerminalProbe.Lines(screen);
        var at = lines.ToList().FindIndex(line => line.StartsWith("tp-port ", StringComparison.Ordinal));
        return at >= 0 && lines.Skip(at + 1).Any(line => line.Length > 0)
            && int.TryParse(lines[at]["tp-port ".Length..], CultureInfo.InvariantCulture, out var port)
            ? port
            : null;
    }

    // PostgreSQL answers an SSLRequest with one byte, so a close with none is the relay's refusal.
    private static async Task<bool> RelayClosesAsync(int port, CancellationToken cancel)
    {
        using var client = new System.Net.Sockets.TcpClient();
        try
        {
            await client.ConnectAsync(System.Net.IPAddress.Loopback, port, cancel);
        }
        catch (System.Net.Sockets.SocketException refused)
        {
            throw new InvalidOperationException($"nothing listens on the relay's port {port}", refused);
        }

        var stream = client.GetStream();
        using var wait = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        wait.CancelAfter(TimeSpan.FromSeconds(10));
        try
        {
            await stream.WriteAsync(new byte[] { 0, 0, 0, 8, 0x04, 0xD2, 0x16, 0x2F }, wait.Token);
            return await stream.ReadAsync(new byte[1], wait.Token) == 0;
        }
        catch (IOException)
        {
            return true;
        }
    }

    [Fact]
    public async Task DecliningAnUnknownHostNeverOpensTheDatabase()
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows SSH and PostgreSQL fixture.");
        var prompts = new DeclineHost();
        var error = await Assert.ThrowsAsync<TableProException>(() => _core.TestConnectionAsync(
            Connection(SshAuthMethod.Password, 22222), Secrets(), prompts, TestContext.Current.CancellationToken));

        Assert.Equal("ssh.host_key_unknown", error.Code);
        Assert.Equal(1, prompts.Count);
    }

    [Fact]
    public async Task AnEncryptedKeyAsksForItsPassphraseThroughTheManagedCallback()
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows SSH and PostgreSQL fixture.");
        var connection = Connection(SshAuthMethod.PrivateKey);
        connection = connection with
        {
            Ssh = connection.Ssh! with { KeyPath = SshTestEnvironment.LockedSshKey, KeyHasPassphrase = false },
        };
        var prompts = new UnlockKey();

        await _core.TestConnectionAsync(connection, Secrets(), prompts, TestContext.Current.CancellationToken);

        Assert.True(prompts.AskedForPassphrase);
    }

    [Fact]
    public async Task CancellingWhileTheHostPromptIsOpenCancelsTheCallback()
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows SSH and PostgreSQL fixture.");
        using var cancel = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        var prompts = new WaitingHost();
        var connect = _core.TestConnectionAsync(Connection(SshAuthMethod.Password, 22222), Secrets(), prompts, cancel.Token);
        await prompts.Entered.Task.WaitAsync(TimeSpan.FromSeconds(30), TestContext.Current.CancellationToken);

        await cancel.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => connect);
        await prompts.Cancelled.Task.WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);
    }

    private static SavedConnection Connection(SshAuthMethod method, int sshPort = 22) =>
        new(null, "SSH PostgreSQL", "postgres", "127.0.0.1", SshTestEnvironment.DatabasePort,
            "tablepro_ssh", "tablepro_ssh", TlsSettings.Disabled,
            Ssh: new SshSettings("127.0.0.1", sshPort, SshTestEnvironment.SshUser, [], method,
                method == SshAuthMethod.PrivateKey ? SshTestEnvironment.SshKey : null));

    private static ConnectionSecrets Secrets() =>
        new(DatabasePassword: SshTestEnvironment.DatabasePassword, SshPassword: SshTestEnvironment.SshPassword);

    public void Dispose()
    {
        _core.Dispose();
        Directory.Delete(_directory, recursive: true);
    }

    private sealed class TrustHost : ICredentialPrompter
    {
        public Task<CredentialAnswer?> PromptAsync(CredentialPrompt prompt, CancellationToken cancellationToken)
        {
            var key = Assert.IsType<PromptPurpose.SshHostKey>(prompt.Purpose);
            Assert.StartsWith("SHA256:", key.Fingerprint, StringComparison.Ordinal);
            Assert.Empty(prompt.Fields);
            return Task.FromResult<CredentialAnswer?>(new CredentialAnswer([]));
        }
    }

    private sealed class DeclineHost : ICredentialPrompter
    {
        public int Count { get; private set; }

        public Task<CredentialAnswer?> PromptAsync(CredentialPrompt prompt, CancellationToken cancellationToken)
        {
            Assert.IsType<PromptPurpose.SshHostKey>(prompt.Purpose);
            Count++;
            return Task.FromResult<CredentialAnswer?>(null);
        }
    }

    private sealed class UnlockKey : ICredentialPrompter
    {
        public bool AskedForPassphrase { get; private set; }

        public Task<CredentialAnswer?> PromptAsync(CredentialPrompt prompt, CancellationToken cancellationToken)
        {
            if (prompt.Purpose is PromptPurpose.SshHostKey)
            {
                return Task.FromResult<CredentialAnswer?>(new CredentialAnswer([]));
            }

            var key = Assert.IsType<PromptPurpose.SshPassphrase>(prompt.Purpose);
            Assert.Equal(SshTestEnvironment.LockedSshKey, key.Path);
            Assert.True(Assert.Single(prompt.Fields).Secret);
            AskedForPassphrase = true;
            return Task.FromResult<CredentialAnswer?>(new CredentialAnswer([SshTestEnvironment.SshPassphrase]));
        }
    }

    private sealed class WaitingHost : ICredentialPrompter
    {
        public TaskCompletionSource Entered { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public TaskCompletionSource Cancelled { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public async Task<CredentialAnswer?> PromptAsync(CredentialPrompt prompt, CancellationToken cancellationToken)
        {
            Assert.IsType<PromptPurpose.SshHostKey>(prompt.Purpose);
            Entered.TrySetResult();
            try
            {
                await Task.Delay(Timeout.InfiniteTimeSpan, cancellationToken);
                return null;
            }
            finally
            {
                Cancelled.TrySetResult();
            }
        }
    }
}
