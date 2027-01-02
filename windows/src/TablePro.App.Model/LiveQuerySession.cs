using TablePro.Editor.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

// The editor of a tab whose query is edited together, and what the tab asks.
public interface ILiveQueryView
{
    // With plain line ends, which the places count in.
    string LiveText { get; }

    IReadOnlyList<LiveSelection> LiveSelections { get; }

    // Places are all in the text as it is.
    void ApplyLive(IReadOnlyList<SharedEdit> edits);

    // Null gives the editor its own history again.
    void SetLiveHistory(ISharedHistory? history);

    void ShowLivePeople(IReadOnlyList<LivePerson> people);

    // A tab that doesn't come to the front. Null without a connection to open one on.
    object? OpenLooseTab(string text);

    // What the tabs hold goes in the session file now. False when it isn't in it.
    bool WriteSession();

    // The one OpenLooseTab just made. Nothing is asked.
    void CloseLooseTab(object tab);

    Task<bool> ConfirmLiveRunAsync(LiveRunWarning warning);
}

public enum LiveRunWarning
{
    JustChanged,
    OlderKey,
}

// One tab whose query is edited together. Every change of the text passes through here once, whoever made it, so the
// editor and the core never have two texts. Everything runs on the UI thread.
public sealed class LiveQuerySession : ISharedHistory
{
    // A change this fresh can be in the statement before the person has read it.
    public static readonly TimeSpan FreshFor = TimeSpan.FromSeconds(3);

    private readonly ILiveQuery _query;
    private readonly ILiveQueryView _view;
    private readonly Action<Action> _post;
    private readonly TimeProvider _clock;
    private readonly List<Touch> _touches = [];
    private bool _scheduled;
    private bool _closed;
    private bool _mayDiffer;

    internal LiveQuerySession(ILiveQuery query, ILiveQueryView view, Action<Action> post, TimeProvider clock)
    {
        _query = query;
        _view = view;
        _post = post;
        _clock = clock;
        State = query.State;
        Reading = Joined(State, new());
    }

    // The state or what is left to read changed.
    public event EventHandler? Changed;

    public LiveState State { get; private set; }

    public LiveReading Reading { get; private set; }

    public LiveNotice? Notice => LiveNotice.Of(State, Reading);

    // The person's own text got no tab, so the session is out of it and the core keeps the text for the next one.
    internal bool WasNotKept { get; private set; }

    public string? ConflictingText => _closed ? null : _query.Conflict();

    // The editor takes the shared text and this history.
    internal void Show()
    {
        var edits = Difference(_view.LiveText, _query.Attach());
        if (edits.Count > 0)
        {
            _view.ApplyLive(edits);
        }

        _view.SetLiveHistory(this);
        _view.ShowLivePeople(State.People);
        Sync();
    }

    // What was typed in the tab while it joined.
    internal void Adopt(string text)
    {
        var edits = Difference(_query.Attach(), text);
        if (edits.Count > 0)
        {
            _query.Edited([.. edits.Select(Live)], LiveUndoStep.New);
        }
    }

    internal void MovedText() => Read(Reading with { HasMovedText = true });

    // The caret or the text changed in the editor. The rest waits for the end of the change.
    public void EditorChanged() => Schedule();

    public void Sync()
    {
        if (_closed)
        {
            return;
        }

        _query.Selected(_view.LiveSelections);
        var taken = _query.Take();
        var reading = Reading;
        if (taken.Mine is { } mine)
        {
            if (!Keep(_view, mine))
            {
                WasNotKept = true;
                Close();
                Changed?.Invoke(this, EventArgs.Empty);
                return;
            }

            _query.Kept();
            reading = reading with { HasMovedText = true };
        }

        Apply(taken.Steps);
        EvenOut();
        if (taken.ChangedWhileAway)
        {
            reading = reading with { HasChangedWhileAway = true };
        }

        // Someone who is out of the vault can have made it.
        if (taken.UnderOlderKey)
        {
            reading = reading with { IsUnderOlderKey = true };
        }

        Show(taken.State, reading);
    }

    public void Acknowledge(LiveNotice notice)
    {
        switch (notice)
        {
            case LiveNotice.OlderKey:
                _query.Decided();
                Read(Reading with { IsUnderOlderKey = false });
                break;
            case LiveNotice.TextMoved:
                Read(Reading with { HasMovedText = false });
                break;
            case LiveNotice.ChangedWhileAway:
                Read(Reading with { HasChangedWhileAway = false });
                break;
            case LiveNotice.Unconfirmed:
                Read(Reading with { HasReadUnconfirmed = true });
                break;
        }

        Sync();
    }

    public void ResumeSending()
    {
        _query.SendAgain();
        Sync();
    }

    public void JoinAgain()
    {
        _query.JoinAgain();
        Sync();
    }

    // False when the person saw another text than the one that is saved now. The session can have ended meanwhile.
    public bool SettleConflict(string shown, bool takeSaved)
    {
        ArgumentNullException.ThrowIfNull(shown);
        Sync();
        if (_closed)
        {
            return true;
        }

        if (_query.SettleConflict(shown, takeSaved) is not { } edits)
        {
            return false;
        }

        Apply([edits]);
        Sync();
        return true;
    }

    public void Saves(string text) => _query.Saves(text);

    // What the person had goes in a tab of its own. False when none has it on the disk, and the core keeps its copy then.
    internal static bool Keep(ILiveQueryView view, string text)
    {
        if (view.OpenLooseTab(text) is not { } tab)
        {
            return false;
        }

        if (view.WriteSession())
        {
            return true;
        }

        view.CloseLooseTab(tab);
        return false;
    }

    public async void SavedQueryChanged()
    {
        try
        {
            await _query.SavedChangedAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The next change of the library asks again.
        }
    }

    // Why a run of this part of the text asks first, or null. It takes no edits: what runs was read before, and has none
    // of them.
    public LiveRunWarning? RunWarning(int start, int length)
    {
        if (Reading.IsUnderOlderKey || State.Undecided)
        {
            return LiveRunWarning.OlderKey;
        }

        ForgetTouches();
        return _touches.Any(touch => touch.Start <= start + length && touch.End >= start) ? LiveRunWarning.JustChanged : null;
    }

    public void Record(SharedEdit edit, SharedStep kind)
    {
        if (_closed)
        {
            return;
        }

        MoveTouches([edit]);
        _query.Edited([Live(edit)], kind == SharedStep.Joined ? LiveUndoStep.Joined : LiveUndoStep.New);
        Schedule();
    }

    public IReadOnlyList<SharedEdit>? Undo() => Replayed(_query.Undo());

    public IReadOnlyList<SharedEdit>? Redo() => Replayed(_query.Redo());

    // The text stays where it is, and the editor has its own history again.
    internal void Close()
    {
        if (_closed)
        {
            return;
        }

        _closed = true;
        _view.SetLiveHistory(null);
        _view.ShowLivePeople([]);
    }

    // What was typed last still goes out.
    internal async Task LeaveAsync()
    {
        Close();
        try
        {
            await _query.LeaveAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The core keeps what didn't go out.
        }

        _query.Dispose();
    }

    // One replacement, from the first character that differs to the last.
    public static IReadOnlyList<SharedEdit> Difference(string old, string next)
    {
        ArgumentNullException.ThrowIfNull(old);
        ArgumentNullException.ThrowIfNull(next);
        if (old == next)
        {
            return [];
        }

        var start = old.AsSpan().CommonPrefixLength(next);
        if (start > 0 && char.IsHighSurrogate(old[start - 1]))
        {
            start--;
        }

        var shorter = Math.Min(old.Length, next.Length) - start;
        var end = 0;
        while (end < shorter && old[^(end + 1)] == next[^(end + 1)])
        {
            end++;
        }

        if (end > 0 && char.IsLowSurrogate(old[^end]))
        {
            end--;
        }

        return [new SharedEdit(start, old.Length - end - start, next[start..^end])];
    }

    private static LiveEdit Live(SharedEdit edit) => new(edit.Offset, edit.RemovedLength, edit.Text);

    private static SharedEdit Shared(LiveEdit edit) => new(edit.At, edit.Delete, edit.Insert);

    private SharedEdit[]? Replayed(IReadOnlyList<LiveEdit>? edits)
    {
        if (edits is null)
        {
            return null;
        }

        SharedEdit[] shared = [.. edits.Select(Shared)];
        _mayDiffer = true;
        Schedule();
        if (!Fits(shared, _view.LiveText.Length))
        {
            return [];
        }

        MoveTouches(shared);
        return shared;
    }

    // The editor throws on a place it doesn't have.
    private static bool Fits(SharedEdit[] edits, int length) => edits.All(edit =>
        edit.Offset >= 0 && edit.RemovedLength >= 0 && edit.RemovedLength <= length - edit.Offset);

    // The two texts are one unless something went wrong, and then the shared one goes on.
    private void EvenOut()
    {
        if (!_mayDiffer)
        {
            return;
        }

        _mayDiffer = false;
        if (_query.State.Phase is LivePhase.Stopped)
        {
            return;
        }

        var edits = Difference(_view.LiveText, _query.Attach());
        if (edits.Count > 0)
        {
            _view.ApplyLive(edits);
        }
    }

    private void Apply(IReadOnlyList<IReadOnlyList<LiveEdit>> steps)
    {
        if (steps.All(step => step.Count == 0))
        {
            return;
        }

        _mayDiffer = true;
        var length = _view.LiveText.Length;
        foreach (var step in steps.Where(step => step.Count > 0))
        {
            SharedEdit[] edits = [.. step.Select(Shared)];
            if (!Fits(edits, length))
            {
                continue;
            }

            length += edits.Sum(edit => edit.Text.Length - edit.RemovedLength);
            MoveTouches(edits);
            var at = _clock.GetTimestamp();
            var delta = 0;
            foreach (var edit in edits.OrderBy(edit => edit.Offset))
            {
                _touches.Add(new Touch(edit.Offset + delta, edit.Offset + delta + edit.Text.Length, at));
                delta += edit.Text.Length - edit.RemovedLength;
            }

            _view.ApplyLive(edits);
        }
    }

    private static LiveReading Joined(LiveState state, LiveReading reading) =>
        state.Phase is LivePhase.Together ? reading with { HasJoined = true } : reading;

    private void Show(LiveState state, LiveReading reading)
    {
        reading = Joined(state, reading);
        if (state == State && reading == Reading)
        {
            return;
        }

        var people = State.People;
        (State, Reading) = (state, reading);
        if (!people.SequenceEqual(state.People))
        {
            _view.ShowLivePeople(state.People);
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }

    private void Read(LiveReading reading) => Show(State, reading);

    private void Schedule()
    {
        if (_scheduled || _closed)
        {
            return;
        }

        _scheduled = true;
        _post(() =>
        {
            _scheduled = false;
            Sync();
        });
    }

    private void MoveTouches(IReadOnlyList<SharedEdit> edits)
    {
        ForgetTouches();
        foreach (var edit in edits.OrderByDescending(edit => edit.Offset))
        {
            for (var index = 0; index < _touches.Count; index++)
            {
                _touches[index] = _touches[index].After(edit);
            }
        }
    }

    private void ForgetTouches() => _touches.RemoveAll(touch => _clock.GetElapsedTime(touch.At) >= FreshFor);

    private readonly record struct Touch(int Start, int End, long At)
    {
        public Touch After(SharedEdit edit) =>
            this with { Start = Moved(Start, edit, past: false), End = Moved(End, edit, past: true) };

        // Past: a place inside what was replaced ends up after the new text.
        private static int Moved(int offset, SharedEdit edit, bool past) =>
            offset <= edit.Offset ? offset
            : offset >= edit.Offset + edit.RemovedLength ? offset + edit.Text.Length - edit.RemovedLength
            : edit.Offset + (past ? edit.Text.Length : 0);
    }
}
