using TablePro.Interop;

namespace TablePro.App.Model.Tests;

internal sealed class FakeDatabase : IAsyncDisposable
{
    public int Disposals { get; private set; }

    public ValueTask DisposeAsync()
    {
        Disposals++;
        return ValueTask.CompletedTask;
    }
}

internal sealed class FakeConnector : IConnector<FakeDatabase>
{
    public List<FakeDatabase> Opened { get; } = [];

    public List<ConnectionSecrets> Attempts { get; } = [];

    // What each attempt asked the core to store once it logged in.
    public List<ConnectionSecrets> Kept { get; } = [];

    // The database each attempt opened the saved connection in, null for its own.
    public List<string?> Databases { get; } = [];

    // Each connect takes the next failure, until none is left.
    public Queue<CoreError> Failures { get; } = new();

    public Gate? Connecting { get; set; }

    public async Task<FakeDatabase> ConnectSavedAsync(
        Guid id,
        string? database,
        ConnectionSecrets secrets,
        ConnectionSecrets keep,
        CancellationToken cancellationToken)
    {
        Databases.Add(database);
        Attempts.Add(secrets);
        Kept.Add(keep);
        return await OpenAsync(cancellationToken);
    }

    // The key each open of a file was given.
    public List<string?> FileKeys { get; } = [];

    public Task<FakeDatabase> OpenFileAsync(
        string path, string? engineId, string? key, CancellationToken cancellationToken)
    {
        FileKeys.Add(key);
        return OpenAsync(cancellationToken);
    }

    // Each team row connect, by the copy's name, with the secrets it logged in with.
    public List<(string Name, ConnectionSecrets Secrets)> SharedRows { get; } = [];

    public async Task<FakeDatabase> ConnectSharedRowAsync(
        TeamConnectionCopy copy,
        string? database,
        ConnectionSecrets secrets,
        CancellationToken cancellationToken)
    {
        Databases.Add(database);
        SharedRows.Add((copy.Connection.Name, secrets));
        return await OpenAsync(cancellationToken);
    }

    private async Task<FakeDatabase> OpenAsync(CancellationToken cancellationToken)
    {
        if (Connecting is { } connecting)
        {
            await connecting.PassAsync(cancellationToken);
        }

        if (Failures.TryDequeue(out var failure))
        {
            throw new TableProException(failure);
        }

        var database = new FakeDatabase();
        Opened.Add(database);
        return database;
    }
}

// The workspace a connection shows: its strip is the truth once connected, as WorkspaceView.Snapshot says.
internal sealed class FakeConnectionView : IConnectionView<FakeDatabase>
{
    public List<string> Shown { get; } = [];

    public List<SessionConnection?> Restores { get; } = [];

    public List<bool> Closes { get; } = [];

    public SessionShare<FakeDatabase>? Share { get; private set; }

    public IReadOnlyList<SessionTab> Strip { get; set; } = [];

    public Func<SecretKind, SecretAnswer?> Answer { get; set; } = _ => null;

    public bool ForgetsHostKey { get; set; }

    public int RecoveriesCancelled { get; private set; }

    public void ShowState(ConnectionState state) => Shown.Add($"state {state}");

    public void ShowConnecting() => Shown.Add("connecting");

    public void ShowConnected(SessionShare<FakeDatabase> share, SessionConnection? restore, bool adopted)
    {
        Share = share;
        Restores.Add(restore);
        Shown.Add(adopted ? "adopted" : "connected");
    }

    public void ShowFailed(CoreError failure) => Shown.Add("failed " + failure.Code);

    public void ShowCancelledKeepsTabs() => Shown.Add("cancelled, tabs kept");

    public Task<SecretAnswer?> AskSecretAsync(
        SecretKind kind, PromptReason reason, Guid id, CancellationToken cancellationToken)
    {
        Shown.Add(reason == PromptReason.NotStored ? $"asked {kind}" : $"asked {kind}, {reason}");
        return Task.FromResult(Answer(kind));
    }

    public Task<SecretAnswer?> AskSecretAsync(
        SecretKind kind, PromptReason reason, SavedConnection copy, CancellationToken cancellationToken) =>
        AskSecretAsync(kind, reason, copy.Id ?? Guid.Empty, cancellationToken);

    // The answers to the questions about a file's key, in turn; none left closes the question.
    public Queue<SecretAnswer> FileKeyAnswers { get; } = new();

    public Task<SecretAnswer?> AskFileKeyAsync(PromptPurpose.FileKey question, CancellationToken cancellationToken)
    {
        Shown.Add($"asked key of {question.Path}, {question.Reason}");
        return Task.FromResult(FileKeyAnswers.TryDequeue(out var answer) ? answer : null);
    }

    public Task<bool> RecoverHostKeyAsync(Guid id, HostKeyFailure failure, CancellationToken cancellationToken)
    {
        Shown.Add("host key " + failure.Host);
        return Task.FromResult(ForgetsHostKey);
    }

    public Task<bool> RecoverHostKeyAsync(SavedConnection copy, HostKeyFailure failure, CancellationToken cancellationToken)
    {
        Shown.Add("host key " + failure.Host + " of " + copy.Name);
        return Task.FromResult(ForgetsHostKey);
    }

    // What the local use question answers, and each question asked, by the uses it named.
    public LocalUseAnswer LocalUseAnswer { get; set; } = LocalUseAnswer.Connect;

    public List<IReadOnlyList<LocalUse>> LocalUseQuestions { get; } = [];

    public Task<LocalUseAnswer> AskLocalUseAsync(LocalUseQuestion question, CancellationToken cancellationToken)
    {
        LocalUseQuestions.Add(question.Uses);
        Shown.Add("asked local use");
        return Task.FromResult(LocalUseAnswer);
    }

    public void CancelRecovery() => RecoveriesCancelled++;

    public Task CloseTabsAsync(bool keepClosed)
    {
        Closes.Add(keepClosed);
        Share = null;
        return Task.CompletedTask;
    }

    public SessionConnection Snapshot(SessionConnection origin, bool withWork) =>
        Share is null ? origin : origin with { Tabs = Strip };
}
