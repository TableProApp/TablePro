using TablePro.Interop;

namespace TablePro.App.Model;

// The core's live editing calls (core ADR 0164).
public interface ILiveCalls
{
    bool CanEditTogether(string vault);

    Task<ILiveQuery> OpenLiveQueryAsync(string vault, string queryId, string saved, string text, Action changed);

    Task<IReadOnlyList<UnsentLiveText>> GetUnsentLiveTextsAsync();

    Task DiscardLiveTextAsync(string vault, string queryId);

    Task StartLiveQueryOverAsync(string vault, string queryId);
}

// Saved is the query as this computer's library has it, sent or not.
public sealed record LiveOrigin(string Vault, string QueryId, string Saved);

// Editing one tab's query together: nothing runs before the person joins, and nothing goes on after they leave.
public sealed class LiveQueryEditing
{
    private const string NotKept = "sync.live.not_kept";
    private const string NoAccess = "sync.live.no_access";

    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly ILiveQueryView _view;
    private readonly Action<Action> _post;
    private readonly TimeProvider _clock;
    private bool _closed;

    public LiveQueryEditing(Func<Task<ITeamCalls>> calls, ILiveQueryView view, Action<Action> post, TimeProvider? clock = null)
    {
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(post);
        _calls = calls;
        _view = view;
        _post = post;
        _clock = clock ?? TimeProvider.System;
    }

    public event EventHandler? Changed;

    public LiveQuerySession? Session { get; private set; }

    public bool IsJoining { get; private set; }

    // Why it ended stays until the person joins again or reads it.
    public LiveNotice? Notice => Session?.Notice ?? Ended;

    private LiveNotice.Ended? Ended { get; set; }

    public async Task JoinAsync(LiveOrigin origin)
    {
        ArgumentNullException.ThrowIfNull(origin);
        if (_closed || IsJoining || Session is not null)
        {
            return;
        }

        IsJoining = true;
        Ended = null;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            await OpenAsync(origin).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            Ended = new LiveNotice.Ended(error.Code, HadJoined: false);
        }
        finally
        {
            IsJoining = false;
        }

        if (!_closed)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    public async Task StartOverAsync(LiveOrigin origin)
    {
        ArgumentNullException.ThrowIfNull(origin);
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            await calls.StartLiveQueryOverAsync(origin.Vault, origin.QueryId).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            Ended = new LiveNotice.Ended(error.Code, HadJoined: false);
            Changed?.Invoke(this, EventArgs.Empty);
            return;
        }

        await JoinAsync(origin).ConfigureAwait(true);
    }

    public void Leave()
    {
        Ended = null;
        End();
        Changed?.Invoke(this, EventArgs.Empty);
    }

    // Where the query can't be edited together any more, one that stopped has nothing to join again.
    public void EndStopped(bool hasLostVault)
    {
        if (Notice is LiveNotice.Stopped stopped)
        {
            Ended = new LiveNotice.Ended(hasLostVault ? NoAccess : stopped.Code, stopped.HadJoined);
            End();
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    public void VaultIsBack()
    {
        if (Ended is { Code: NoAccess })
        {
            Ended = null;
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // The tab closes. What was typed last still goes out.
    public void Close()
    {
        _closed = true;
        End();
    }

    public void Acknowledge(LiveNotice notice)
    {
        if (notice is LiveNotice.Ended)
        {
            Ended = null;
            Changed?.Invoke(this, EventArgs.Empty);
        }
        else
        {
            Session?.Acknowledge(notice);
        }
    }

    internal Task<bool> ConfirmRunAsync(LiveRunWarning warning) => _view.ConfirmLiveRunAsync(warning);

    private async Task OpenAsync(LiveOrigin origin)
    {
        var sent = _view.LiveText;
        LiveQuerySession? session = null;
        var calls = await _calls().ConfigureAwait(true);
        var query = await calls.OpenLiveQueryAsync(
            origin.Vault,
            origin.QueryId,
            origin.Saved,
            sent,
            () => _post(() => session?.Sync())).ConfigureAwait(true);
        session = new LiveQuerySession(query, _view, _post, _clock);
        if (_closed)
        {
            _ = session.LeaveAsync();
            return;
        }

        var typed = _view.LiveText;
        var shared = query.Attach();
        if (shared == sent)
        {
            session.Adopt(typed);
        }
        else if (typed != shared && !TeamQueryOrigin.SameText(typed, origin.Saved))
        {
            // The others have another text. This person's own isn't poured into it.
            if (!LiveQuerySession.Keep(_view, typed))
            {
                Ended = new LiveNotice.Ended(NotKept, HadJoined: false);
                _ = session.LeaveAsync();
                return;
            }

            session.MovedText();
        }

        Session = session;
        session.Changed += OnSessionChanged;
        session.Show();
        EndIfStopped(session);
    }

    private void OnSessionChanged(object? sender, EventArgs e)
    {
        if (sender is LiveQuerySession session && session == Session)
        {
            EndIfStopped(session);
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    private void EndIfStopped(LiveQuerySession session)
    {
        var code = session.WasNotKept ? NotKept
            : session.State.Phase is LivePhase.Stopped { CanJoinAgain: false } stopped ? stopped.Code
            : null;
        if (session == Session && code is not null)
        {
            Ended = new LiveNotice.Ended(code, HadJoined: true);
            End();
        }
    }

    private void End()
    {
        if (Session is not { } session)
        {
            return;
        }

        Session = null;
        session.Changed -= OnSessionChanged;
        _ = session.LeaveAsync();
    }
}
