using TablePro.Editor.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The core's side of one query: the shared text, and what others did since the last Take.
internal sealed class FakeLiveQuery(string text) : ILiveQuery
{
    private readonly List<IReadOnlyList<LiveEdit>> _steps = [];

    public string Text { get; private set; } = text;

    public LiveState Next { get; set; } = new(new LivePhase.Together());

    public string? Mine { get; set; }

    public bool ChangedWhileAway { get; set; }

    public bool UnderOlderKey { get; set; }

    public string? Saved { get; set; }

    public List<string> Calls { get; } = [];

    public IReadOnlyList<LiveEdit>? NextUndo { get; set; }

    public string? UndoBecomes { get; set; }

    public LiveState State => Next;

    public string Attach() => Text;

    public void Others(params LiveEdit[] edits)
    {
        Change(edits);
        _steps.Add(edits);
    }

    // A step that isn't what the text went through.
    public void Gives(LiveEdit edit, string text)
    {
        _steps.Add([edit]);
        Text = text;
    }

    public void Edited(IReadOnlyList<LiveEdit> edits, LiveUndoStep kind)
    {
        Calls.Add($"{kind} " + string.Join(' ', edits.Select(edit => $"{edit.At}-{edit.Delete}+{edit.Insert}")));
        Change(edits);
    }

    public void Selected(IReadOnlyList<LiveSelection> selections)
    {
    }

    public IReadOnlyList<LiveEdit>? Undo()
    {
        if (UndoBecomes is { } text)
        {
            Text = text;
        }
        else
        {
            Change(NextUndo ?? []);
        }

        return NextUndo;
    }

    public IReadOnlyList<LiveEdit>? Redo() => null;

    public LiveTaken Take()
    {
        var taken = new LiveTaken([.. _steps], Mine, ChangedWhileAway, UnderOlderKey, Next);
        _steps.Clear();
        (Mine, ChangedWhileAway, UnderOlderKey) = (null, false, false);
        return taken;
    }

    public void Kept() => Calls.Add("kept");

    public void Decided() => Calls.Add("decided");

    public void SendAgain() => Calls.Add("resume");

    public void Saves(string text) => Calls.Add("saves " + text);

    public Task SavedChangedAsync()
    {
        Calls.Add("saved changed");
        return Task.CompletedTask;
    }

    public string? Conflict() => Saved;

    public IReadOnlyList<LiveEdit>? SettleConflict(string shown, bool takeSaved)
    {
        Calls.Add($"settle {takeSaved}");
        if (shown != Saved)
        {
            return null;
        }

        IReadOnlyList<LiveEdit> edits = takeSaved ? [new LiveEdit(0, Text.Length, Saved!)] : [];
        Saved = null;
        Change(edits);
        return edits;
    }

    public void JoinAgain() => Calls.Add("join again");

    public Task LeaveAsync()
    {
        Calls.Add("leave");
        return Task.CompletedTask;
    }

    public void Dispose() => Calls.Add("dispose");

    private void Change(IReadOnlyList<LiveEdit> edits)
    {
        foreach (var edit in edits.OrderByDescending(edit => edit.At))
        {
            Text = Text.Remove(edit.At, edit.Delete).Insert(edit.At, edit.Insert);
        }
    }
}

internal sealed class FakeLiveView(FakeQueryView view) : ILiveQueryView
{
    public List<string> LooseTabs { get; } = [];

    // False once the connection is gone.
    public bool MakesTabs { get; set; } = true;

    // False while the session file can't be written.
    public bool WritesSession { get; set; } = true;

    public ISharedHistory? History { get; private set; }

    public IReadOnlyList<LivePerson> People { get; private set; } = [];

    public List<LiveRunWarning> Warnings { get; } = [];

    public bool Runs { get; set; } = true;

    public string LiveText => view.WholeText;

    public IReadOnlyList<LiveSelection> LiveSelections => [new LiveSelection(view.Caret, view.Caret)];

    public void ApplyLive(IReadOnlyList<SharedEdit> edits)
    {
        foreach (var edit in edits.OrderByDescending(edit => edit.Offset))
        {
            Change(edit);
        }
    }

    public void SetLiveHistory(ISharedHistory? history) => History = history;

    public void ShowLivePeople(IReadOnlyList<LivePerson> people) => People = people;

    public object? OpenLooseTab(string text)
    {
        if (!MakesTabs)
        {
            return null;
        }

        LooseTabs.Add(text);
        return text;
    }

    public bool WriteSession() => WritesSession;

    public void CloseLooseTab(object tab) => LooseTabs.Remove((string)tab);

    public Task<bool> ConfirmLiveRunAsync(LiveRunWarning warning)
    {
        Warnings.Add(warning);
        return Task.FromResult(Runs);
    }

    // As the editor does for the person: the text, then the history.
    public void Type(int at, string text, int removed = 0)
    {
        var edit = new SharedEdit(at, removed, text);
        Change(edit);
        History?.Record(edit, SharedStep.New);
    }

    private void Change(SharedEdit edit) =>
        view.WholeText = view.WholeText.Remove(edit.Offset, edit.RemovedLength).Insert(edit.Offset, edit.Text);
}

internal sealed class TestClock : TimeProvider
{
    private readonly List<Timer> _timers = [];
    private TimeSpan _passed;

    public override long TimestampFrequency => TimeSpan.TicksPerSecond;

    public override long GetTimestamp() => _passed.Ticks;

    public void Pass(TimeSpan time)
    {
        _passed += time;
        foreach (var timer in _timers.Where(timer => timer.Due <= _passed).ToList())
        {
            _timers.Remove(timer);
            timer.Ring();
        }
    }

    public override ITimer CreateTimer(TimerCallback callback, object? state, TimeSpan dueTime, TimeSpan period)
    {
        var timer = new Timer(this, () => callback(state));
        timer.Change(dueTime, period);
        return timer;
    }

    private sealed class Timer(TestClock clock, Action ring) : ITimer
    {
        public TimeSpan Due { get; private set; }

        public void Ring() => ring();

        public bool Change(TimeSpan dueTime, TimeSpan period)
        {
            clock._timers.Remove(this);
            if (dueTime != Timeout.InfiniteTimeSpan)
            {
                Due = clock._passed + dueTime;
                clock._timers.Add(this);
            }

            return true;
        }

        public void Dispose() => clock._timers.Remove(this);

        public ValueTask DisposeAsync()
        {
            Dispose();
            return ValueTask.CompletedTask;
        }
    }
}

internal sealed partial class FakeTeamCalls
{
    public HashSet<string> LiveVaults { get; } = new(StringComparer.Ordinal);

    public List<UnsentLiveText> UnsentLive { get; } = [];

    // What the core opens, from what the tab sent.
    public Func<string, FakeLiveQuery> Opens { get; set; } = text => new FakeLiveQuery(text);

    public FakeLiveQuery? Live { get; private set; }

    // Called as the core's thread calls it.
    public Action? LiveChanged { get; private set; }

    public TaskCompletionSource? LiveGate { get; set; }

    public bool CanEditTogether(string vault) => LiveVaults.Contains(vault);

    public async Task<ILiveQuery> OpenLiveQueryAsync(string vault, string queryId, string saved, string text, Action changed)
    {
        await Answer($"open live {vault} {queryId} {saved}", true).ConfigureAwait(true);
        if (LiveGate is { } gate)
        {
            await gate.Task.ConfigureAwait(true);
        }

        LiveChanged = changed;
        return Live = Opens(text);
    }

    // Not noted: each read of the library asks.
    public Task<IReadOnlyList<UnsentLiveText>> GetUnsentLiveTextsAsync() => Fails.TryGetValue("unsent live", out var error)
        ? Task.FromException<IReadOnlyList<UnsentLiveText>>(new TableProException(error))
        : Task.FromResult<IReadOnlyList<UnsentLiveText>>([.. UnsentLive]);

    public async Task DiscardLiveTextAsync(string vault, string queryId)
    {
        await Answer($"discard live {vault} {queryId}", true).ConfigureAwait(true);
        UnsentLive.RemoveAll(text => text.Vault == vault && text.QueryId == queryId);
    }

    public Task StartLiveQueryOverAsync(string vault, string queryId) => Answer($"start over {vault} {queryId}", true);
}
