using TablePro.Interop;

namespace TablePro.App.Model;

public enum ConnectionState
{
    NotConnected,
    Connecting,
    Connected,
    Failed,
}

public sealed record SecretAnswer(string Secret, bool Save)
{
    // A record's ToString prints every property, and this one holds a password.
    private bool PrintMembers(System.Text.StringBuilder builder)
    {
        builder.Append("Secret = [REDACTED], Save = ").Append(Save);
        return true;
    }
}

// The core calls a connect makes.
public interface IConnector<TSession>
{
    // The core stores keep once it logs in, against the record it connected with, so an edit saved meanwhile wins.
    // Database, in place of the saved one, opens the connection in another of the server's databases.
    Task<TSession> ConnectSavedAsync(
        Guid id,
        string? database,
        ConnectionSecrets secrets,
        ConnectionSecrets keep,
        CancellationToken cancellationToken);

    Task<TSession> OpenFileAsync(string path, string? engineId, string? key, CancellationToken cancellationToken);

    // A team's copy, which this computer never saves: it logs in with secrets and the prompter's answers only.
    Task<TSession> ConnectSharedRowAsync(
        TeamConnectionCopy copy,
        string? database,
        ConnectionSecrets secrets,
        CancellationToken cancellationToken);
}

// What a team row's connect reads from Team Library, at each connect so a teammate's change since is the one used.
public interface ITeamRowLogins
{
    LocalUseConsent Consent { get; }

    // The row as the team holds it now; null when the team no longer lists it.
    Task<TeamConnectionRow?> FindAsync(SessionTeamRow row);

    IReadOnlyList<LocalUse> LocalUses(TeamConnectionRow row);

    // Null when the team's secrets could not be read for where the row points; the connect then asks for them.
    Task<ConnectionSecrets?> SecretsAsync(TeamConnectionRow row);
}

// What an open connection shows and asks while it connects and closes; its tabs live in the view.
public interface IConnectionView<TSession>
    where TSession : class, IAsyncDisposable
{
    void ShowState(ConnectionState state);

    void ShowConnecting();

    // Adopted: a session another window's workspace opened, for a tab moved here.
    void ShowConnected(SessionShare<TSession> share, SessionConnection? restore, bool adopted);

    void ShowFailed(CoreError failure);

    void ShowCancelledKeepsTabs();

    // Null when the dialog was closed, which cancels the connect.
    Task<SecretAnswer?> AskSecretAsync(
        SecretKind kind, PromptReason reason, Guid id, CancellationToken cancellationToken);

    // The same for a team's copy, which the library does not hold.
    Task<SecretAnswer?> AskSecretAsync(
        SecretKind kind, PromptReason reason, SavedConnection copy, CancellationToken cancellationToken);

    // The same for the key of an encrypted file, which the question names.
    Task<SecretAnswer?> AskFileKeyAsync(PromptPurpose.FileKey question, CancellationToken cancellationToken);

    // True once the changed key is forgotten, so the connect is tried again and asks about the new one.
    Task<bool> RecoverHostKeyAsync(Guid id, HostKeyFailure failure, CancellationToken cancellationToken);

    // The same for a team's copy, which the library does not hold.
    Task<bool> RecoverHostKeyAsync(SavedConnection copy, HostKeyFailure failure, CancellationToken cancellationToken);

    // Before a team row signs in with this computer's own credentials, which only a connect the person started asks.
    Task<LocalUseAnswer> AskLocalUseAsync(LocalUseQuestion question, CancellationToken cancellationToken);

    void CancelRecovery();

    Task CloseTabsAsync(bool keepClosed);

    // Until it connects, the tabs it was saved with are still to come; once connected, the strip is the truth.
    SessionConnection Snapshot(SessionConnection origin, bool withWork);
}

// A saved connection is reopened by id, a file opened without saving by its path, a team's copy by its team and id.
public sealed class ConnectionLife<TSession>
    where TSession : class, IAsyncDisposable
{
    private readonly IConnectionView<TSession> _view;
    private readonly IConnector<TSession> _connector;
    private readonly ITeamRowLogins? _teamRows;
    private CancellationTokenSource? _connecting;
    private SessionConnection? _restore;
    // A reconnect's tabs wait in _restore, so cancelling its connect keeps the item to retry instead of closing it.
    private bool _keepOnCancel;
    // The next connect is the person's, which may ask before a team row uses this computer's credentials.
    private bool _byPerson;
    private ConnectionSecrets _typed = ConnectionSecrets.None;
    // What a connect started with when its access token was turned down. The next one the person asks for that would
    // start the same way asks for a token first, rather than send that one again.
    private ConnectionSecrets? _refused;

    public ConnectionLife(
        SessionConnection origin,
        IConnectionView<TSession> view,
        IConnector<TSession> connector,
        ITeamRowLogins? teamRows = null)
    {
        ArgumentNullException.ThrowIfNull(origin);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(connector);
        Origin = origin;
        _restore = origin.Tabs.Count > 0 ? origin : null;
        _view = view;
        _connector = connector;
        _teamRows = teamRows;
    }

    // Raised when a connect the user cancelled is over, so the window can take the connection away.
    public event EventHandler? Cancelled;

    public SessionConnection Origin { get; private set; }

    public ConnectionState State { get; private set; }

    public SessionShare<TSession>? Share { get; private set; }

    public TSession? Session => Share?.Session;

    // The saved connection or the file, in whichever of its databases it is open.
    public bool Matches(Guid? connectionId, string? filePath) =>
        connectionId is not null
            ? connectionId == Origin.ConnectionId
            : filePath is not null && string.Equals(filePath, Origin.FilePath, StringComparison.OrdinalIgnoreCase);

    public bool Matches(SessionTeamRow row) =>
        row is not null
        && Origin.TeamRow is { } own
        && string.Equals(own.Team, row.Team, StringComparison.Ordinal)
        && string.Equals(own.Item, row.Item, StringComparison.OrdinalIgnoreCase);

    // The same connection open in the same database, so a tab of one runs on the other's session.
    public bool IsSame(SessionConnection other)
    {
        ArgumentNullException.ThrowIfNull(other);
        var same = other.TeamRow is { } row ? Matches(row) : Origin.TeamRow is null && Matches(other.ConnectionId, other.FilePath);
        return same && string.Equals(other.Database, Origin.Database, StringComparison.Ordinal);
    }

    public void Rename(string name) => Origin = Origin with { Name = name };

    // A file or a team's copy is now open as the connection the person saved for it, from its next connect on.
    public void Become(Guid id, string name)
    {
        Origin = Saved(Origin);
        _restore = _restore is { } restore ? Saved(restore) : null;

        SessionConnection Saved(SessionConnection opened) =>
            opened with { ConnectionId = id, FilePath = null, TeamRow = null, Name = name };
    }

    public void SetEngine(string engineId, string? recordedType = null) =>
        Origin = Origin with { EngineId = engineId, RecordedType = recordedType };

    // ByPerson: the person asked for this connect, so a team row may ask before it uses this computer's credentials.
    public async Task ConnectAsync(bool byPerson = false)
    {
        if (State is ConnectionState.Connecting or ConnectionState.Connected)
        {
            return;
        }

        _byPerson |= byPerson;
        await RunConnectAsync().ConfigureAwait(true);
    }

    // The next connect is the person's: the item was opened from the list, and connects once it shows.
    public void ConnectWhenShownByPerson() => _byPerson = true;

    // What the form that saved the connection held, for the next connect alone: only a key that is given, not one read
    // from Credential Manager, has the core say that the file did not need it.
    public void ConnectNextWith(ConnectionSecrets typed)
    {
        ArgumentNullException.ThrowIfNull(typed);
        if (State is not (ConnectionState.Connecting or ConnectionState.Connected))
        {
            _typed = typed;
        }
    }

    // The core read the saved connection as the connect began, so one saved since takes a connect that starts over.
    public Task RestartConnectAsync()
    {
        _refused = null;
        // A connect the user cancelled is still ending, and ends as cancelled.
        if (State != ConnectionState.Connecting
            || _connecting is not { } superseded
            || superseded.IsCancellationRequested)
        {
            return Task.CompletedTask;
        }

        // Cleared first, so the old connect's end leaves the state to the new one.
        _connecting = null;
        superseded.Cancel();
        _view.CancelRecovery();
        return RunConnectAsync();
    }

    public void CancelConnect()
    {
        _connecting?.Cancel();
        _view.CancelRecovery();
    }

    // The same connection in another window, on the same session, ready for the tab moved into it.
    public void Adopt(ConnectionLife<TSession> connected)
    {
        ArgumentNullException.ThrowIfNull(connected);
        var share = connected.Share ?? throw new InvalidOperationException("Only a connected workspace gives up a tab.");
        Share = share.Hold();
        SetState(ConnectionState.Connected);
        _view.ShowConnected(share, null, adopted: true);
    }

    // A reconnect keeps the tabs and the closed tabs for the next session; only their own connections end with it.
    public async Task DisconnectAsync(bool keepTabs = false)
    {
        CancelConnect();
        _keepOnCancel = keepTabs;
        if (keepTabs && State == ConnectionState.Connected && Snapshot() is { Tabs.Count: > 0 } tabs)
        {
            _restore = tabs;
        }

        var share = Share;
        Share = null;
        await _view.CloseTabsAsync(keepClosed: keepTabs).ConfigureAwait(true);
        if (share is not null)
        {
            await share.ReleaseAsync().ConfigureAwait(true);
        }

        SetState(ConnectionState.NotConnected);
    }

    // Tabs still to come keep the work they were saved with, since nothing has asked about it yet.
    public SessionConnection Snapshot(bool withWork = false) => _view.Snapshot(_restore ?? Origin, withWork);

    private async Task RunConnectAsync()
    {
        using var connecting = new CancellationTokenSource();
        _connecting = connecting;
        SetState(ConnectionState.Connecting);
        _view.ShowConnecting();
        var byPerson = _byPerson;
        _byPerson = false;
        var typed = _typed;
        _typed = ConnectionSecrets.None;
        try
        {
            var session = Origin.ConnectionId is { } id
                ? await ConnectSavedAsync(id, typed, byPerson, connecting.Token).ConfigureAwait(true)
                : Origin.TeamRow is { } row
                    ? await ConnectTeamRowAsync(row, byPerson, connecting.Token).ConfigureAwait(true)
                    : await OpenFileAsync(Origin.FilePath!, connecting.Token).ConfigureAwait(true);
            // The core checks the token only until the server answers, so its session can arrive after a cancel.
            if (connecting.IsCancellationRequested)
            {
                await DiscardAsync(session).ConfigureAwait(true);
                connecting.Token.ThrowIfCancellationRequested();
            }

            var share = new SessionShare<TSession>(session);
            Share = share;
            SetState(ConnectionState.Connected);
            _view.ShowConnected(share, _restore, adopted: false);
            _restore = null;
            _keepOnCancel = false;
            _refused = null;
        }
        catch (OperationCanceledException) when (ReferenceEquals(_connecting, connecting))
        {
            SetState(ConnectionState.NotConnected);
            if (_keepOnCancel)
            {
                _view.ShowCancelledKeepsTabs();
            }
            else
            {
                Cancelled?.Invoke(this, EventArgs.Empty);
            }
        }
        catch (TableProException exception) when (ReferenceEquals(_connecting, connecting))
        {
            SetState(ConnectionState.Failed);
            _view.ShowFailed(exception.Error);
        }
        catch (Exception exception) when (exception is OperationCanceledException or TableProException)
        {
            // A connect started over in its place shows its own outcome.
        }
        finally
        {
            if (ReferenceEquals(_connecting, connecting))
            {
                _connecting = null;
            }
        }
    }

    // An encrypted file asks for its key until one opens it. No saved connection stands behind it to keep the key.
    private async Task<TSession> OpenFileAsync(string path, CancellationToken cancellationToken)
    {
        var engineId = string.IsNullOrEmpty(Origin.EngineId) ? null : Origin.EngineId;
        string? key = null;
        while (true)
        {
            try
            {
                return await _connector.OpenFileAsync(path, engineId, key, cancellationToken).ConfigureAwait(true);
            }
            catch (TableProException exception) when (FileKeys.Question(exception.Error) is { } question)
            {
                key = (await AskFileKeyAsync(question, cancellationToken).ConfigureAwait(true)).Secret;
            }
        }
    }

    // Asked again after each wrong key, since nothing but the file says which one is right.
    private async Task<SecretAnswer> AskFileKeyAsync(PromptPurpose.FileKey question, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return await _view.AskFileKeyAsync(question, cancellationToken).ConfigureAwait(true)
            ?? throw new OperationCanceledException(cancellationToken);
    }

    // A secret with none saved is asked for, as macOS asks; closing the dialog cancels the connect. An access token the
    // server turned down is asked for once more, when the person asked for the connect.
    private async Task<TSession> ConnectSavedAsync(
        Guid id, ConnectionSecrets typed, bool byPerson, CancellationToken cancellationToken)
    {
        var secrets = typed;
        var remembered = ConnectionSecrets.None;
        var prompted = new HashSet<SecretKind>();
        var replaced = new HashSet<string>(StringComparer.Ordinal);

        async Task AskAsync(SecretKind kind, PromptReason reason)
        {
            _ = prompted.Add(kind);
            var answer = await _view.AskSecretAsync(kind, reason, id, cancellationToken).ConfigureAwait(true)
                ?? throw new OperationCanceledException(cancellationToken);
            secrets = WithSecret(secrets, kind, answer.Secret);
            if (answer.Save)
            {
                remembered = WithSecret(remembered, kind, answer.Secret);
            }
        }

        if (byPerson && typed == _refused)
        {
            await AskAsync(SecretKind.DatabasePassword, PromptReason.Rejected).ConfigureAwait(true);
        }

        while (true)
        {
            try
            {
                return await _connector.ConnectSavedAsync(id, Origin.Database, secrets, remembered, cancellationToken)
                    .ConfigureAwait(true);
            }
            catch (TableProException exception)
                when (exception.Error.HostKey is { TrustAllowed: true } key && replaced.Add(key.Host))
            {
                if (!await _view.RecoverHostKeyAsync(id, exception.Error.HostKey!, cancellationToken)
                    .ConfigureAwait(true))
                {
                    throw;
                }
            }
            catch (TableProException exception) when (exception.Code == "keyring.secret_not_stored")
            {
                var kind = exception.Error.Secret ?? SecretKind.DatabasePassword;
                if (prompted.Contains(kind))
                {
                    throw;
                }

                await AskAsync(kind, PromptReason.NotStored).ConfigureAwait(true);
            }
            catch (TableProException exception) when (AccessTokens.NeedsAnother(exception.Error))
            {
                cancellationToken.ThrowIfCancellationRequested();
                _refused = typed;
                if (!byPerson || prompted.Contains(SecretKind.DatabasePassword))
                {
                    throw;
                }

                await AskAsync(SecretKind.DatabasePassword, PromptReason.Rejected).ConfigureAwait(true);
            }
            catch (TableProException exception) when (FileKeys.Question(exception.Error) is { } question)
            {
                var answer = await AskFileKeyAsync(question, cancellationToken).ConfigureAwait(true);
                secrets = secrets with { DatabasePassword = answer.Secret };
                // Only the answer that opens the file is kept, so one that did not is forgotten with its choice.
                remembered = remembered with { DatabasePassword = answer.Save ? answer.Secret : null };
            }
        }
    }

    // Read from the team at each connect. A row that would use this computer's credentials asks first, once per
    // destination; Cancel cancels the connect as closing a password prompt does. A secret the team keeps none of is
    // asked for and lasts the session only, as is an access token in place of one the server turned down.
    private async Task<TSession> ConnectTeamRowAsync(SessionTeamRow row, bool byPerson, CancellationToken cancellationToken)
    {
        var rows = _teamRows ?? throw new TableProException(TeamConnections.Gone);
        var found = await rows.FindAsync(row).ConfigureAwait(true) ?? throw new TableProException(TeamConnections.Gone);
        cancellationToken.ThrowIfCancellationRequested();
        var refusal = await rows.Consent.CheckAsync(
                found,
                () => rows.LocalUses(found),
                byPerson,
                question => _view.AskLocalUseAsync(question, cancellationToken))
            .ConfigureAwait(true);
        if (refusal == LocalUseConsent.Declined)
        {
            throw new OperationCanceledException(cancellationToken);
        }

        if (refusal is not null)
        {
            throw new TableProException(refusal);
        }

        var kept = await rows.SecretsAsync(found).ConfigureAwait(true) ?? ConnectionSecrets.None;
        var secrets = kept;
        var prompted = new HashSet<SecretKind>();
        var replaced = new HashSet<string>(StringComparer.Ordinal);

        async Task AskAsync(SecretKind kind, PromptReason reason)
        {
            _ = prompted.Add(kind);
            var answer = await _view.AskSecretAsync(kind, reason, found.Connection, cancellationToken).ConfigureAwait(true)
                ?? throw new OperationCanceledException(cancellationToken);
            secrets = WithSecret(secrets, kind, answer.Secret);
        }

        cancellationToken.ThrowIfCancellationRequested();
        if (byPerson && kept == _refused)
        {
            await AskAsync(SecretKind.DatabasePassword, PromptReason.Rejected).ConfigureAwait(true);
        }

        while (true)
        {
            cancellationToken.ThrowIfCancellationRequested();
            try
            {
                return await _connector.ConnectSharedRowAsync(found.Copy, Origin.Database, secrets, cancellationToken)
                    .ConfigureAwait(true);
            }
            catch (TableProException exception)
                when (exception.Error.HostKey is { TrustAllowed: true } key && replaced.Add(key.Host))
            {
                if (!await _view.RecoverHostKeyAsync(found.Connection, exception.Error.HostKey!, cancellationToken)
                    .ConfigureAwait(true))
                {
                    throw;
                }
            }
            catch (TableProException exception) when (exception.Code == "keyring.secret_not_stored")
            {
                var kind = exception.Error.Secret ?? SecretKind.DatabasePassword;
                if (prompted.Contains(kind))
                {
                    throw;
                }

                await AskAsync(kind, PromptReason.NotStored).ConfigureAwait(true);
            }
            catch (TableProException exception) when (AccessTokens.NeedsAnother(exception.Error))
            {
                cancellationToken.ThrowIfCancellationRequested();
                _refused = kept;
                if (!byPerson || prompted.Contains(SecretKind.DatabasePassword))
                {
                    throw;
                }

                await AskAsync(SecretKind.DatabasePassword, PromptReason.Rejected).ConfigureAwait(true);
            }
            catch (TableProException exception) when (FileKeys.Question(exception.Error) is { } question)
            {
                var answer = await AskFileKeyAsync(question, cancellationToken).ConfigureAwait(true);
                secrets = secrets with { DatabasePassword = answer.Secret };
            }
        }
    }

    private static async Task DiscardAsync(TSession session)
    {
        try
        {
            await session.DisposeAsync().ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // The session lets go of its connection even when the close fails, and this connect still ends cancelled.
        }
    }

    private static ConnectionSecrets WithSecret(ConnectionSecrets secrets, SecretKind kind, string value) => kind switch
    {
        SecretKind.SshPassword => secrets with { SshPassword = value },
        SecretKind.SshPassphrase => secrets with { SshPassphrase = value },
        _ => secrets with { DatabasePassword = value },
    };

    private void SetState(ConnectionState state)
    {
        State = state;
        _view.ShowState(state);
    }
}

// Connects through the core, asking for secrets and SSH answers through the prompter.
public sealed class CoreConnector : IConnector<DatabaseSession>
{
    private readonly TableProCore _core;
    private readonly ICredentialPrompter _prompter;

    public CoreConnector(TableProCore core, ICredentialPrompter prompter)
    {
        ArgumentNullException.ThrowIfNull(core);
        ArgumentNullException.ThrowIfNull(prompter);
        _core = core;
        _prompter = prompter;
    }

    public Task<DatabaseSession> ConnectSavedAsync(
        Guid id,
        string? database,
        ConnectionSecrets secrets,
        ConnectionSecrets keep,
        CancellationToken cancellationToken) =>
        _core.ConnectAsync(id, secrets, _prompter, keep, database, cancellationToken);

    public Task<DatabaseSession> OpenFileAsync(
        string path, string? engineId, string? key, CancellationToken cancellationToken) =>
        _core.OpenFileAsync(new FileOpenOptions(path, engineId, Key: key), cancellationToken);

    public Task<DatabaseSession> ConnectSharedRowAsync(
        TeamConnectionCopy copy,
        string? database,
        ConnectionSecrets secrets,
        CancellationToken cancellationToken) =>
        _core.ConnectSharedRowAsync(copy, secrets, _prompter, database, cancellationToken);
}
