using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Places are UTF-16 units in the text with plain line ends, as the editor keeps it.
public readonly record struct LiveEdit(int At, int Delete, string Insert);

// Head is where the caret is.
public readonly record struct LiveSelection(int Anchor, int Head);

public enum LiveUndoStep
{
    New,

    // Goes on with the step before, as one run of typing.
    Joined,
}

public abstract record LivePhase
{
    private LivePhase()
    {
    }

    public sealed record Together : LivePhase;

    public sealed record CatchingUp : LivePhase;

    public sealed record Offline : LivePhase;

    // This computer has no key yet for what the others typed.
    public sealed record WaitingForKey : LivePhase;

    // Without CanJoinAgain the query has to be opened again.
    public sealed record Stopped(string Code, bool CanJoinAgain) : LivePhase;
}

// Somebody else with the query open. One person may have it open twice. Color is from 0 to 7, the same on every device in
// the vault. Uncompared: for minutes nothing has shown that they see the same text.
public sealed record LivePerson(
    string Account,
    string Session,
    int Color,
    IReadOnlyList<LiveSelection> Selections,
    bool Uncompared = false)
{
    public bool Equals(LivePerson? other) =>
        other is not null && Account == other.Account && Session == other.Session && Color == other.Color
        && Uncompared == other.Uncompared && Selections.SequenceEqual(other.Selections);

    public override int GetHashCode() => HashCode.Combine(Account, Session, Color, Uncompared, Selections.Count);
}

public sealed record LiveState(LivePhase Phase)
{
    // Something typed here is only on this computer.
    public bool Unsent { get; init; }

    public bool TooLong { get; init; }

    public bool SendingStopped { get; init; }

    // The text came under an older key than the vault has now.
    public bool Undecided { get; init; }

    // Nobody is here who has the same text, so it is the server's word alone.
    public bool Unconfirmed { get; init; }

    public bool Conflict { get; init; }

    // Why what was typed could not be kept on this computer.
    public string? NotStored { get; init; }

    public bool CanUndo { get; init; }

    public bool CanRedo { get; init; }

    public IReadOnlyList<LivePerson> People { get; init; } = [];

    public bool Equals(LiveState? other) =>
        other is not null && Phase == other.Phase && Unsent == other.Unsent && TooLong == other.TooLong
        && SendingStopped == other.SendingStopped && Undecided == other.Undecided && Unconfirmed == other.Unconfirmed
        && Conflict == other.Conflict && NotStored == other.NotStored && CanUndo == other.CanUndo
        && CanRedo == other.CanRedo && People.SequenceEqual(other.People);

    public override int GetHashCode() => HashCode.Combine(Phase, Unsent, Conflict, Undecided, CanUndo, CanRedo, People.Count);
}

// What came since the last one. The places of the edits in one step are all in the text before it. Mine is what the
// person had where the others have another text: it goes in a tab of its own, and nothing is sent before Kept.
public sealed record LiveTaken(
    IReadOnlyList<IReadOnlyList<LiveEdit>> Steps,
    string? Mine,
    bool ChangedWhileAway,
    bool UnderOlderKey,
    LiveState State);

// Why a text that never reached the others can't go out from here any more.
public enum LiveTextBlock
{
    VaultLost,
    ReadOnly,

    // The vault takes no changes, or has no live editing now.
    TurnedOff,
    QueryDeleted,
}

// Text is null when a later version of the app wrote it. Blocked is null when it goes out once the query is open again.
public sealed record UnsentLiveText(string Vault, string QueryId, string? Text, LiveTextBlock? Blocked);

// One query edited together with others (core ADR 0164). Only the tasks wait for anything.
public interface ILiveQuery : IDisposable
{
    // The text for the editor. From this call on Take has to follow each change.
    string Attach();

    LiveState State { get; }

    // What the person changed, before the editor takes anything else.
    void Edited(IReadOnlyList<LiveEdit> edits, LiveUndoStep kind);

    void Selected(IReadOnlyList<LiveSelection> selections);

    // What the editor has to change, null when there is nothing to undo.
    IReadOnlyList<LiveEdit>? Undo();

    IReadOnlyList<LiveEdit>? Redo();

    LiveTaken Take();

    void Kept();

    void Decided();

    void SendAgain();

    // Right before the app saves text.
    void Saves(string text);

    // After the vault's queries changed on this computer.
    Task SavedChangedAsync();

    // The saved text that changed the same lines as this one.
    string? Conflict();

    // Shown is what Conflict said when the person looked. Null when another text was saved since, and nothing is settled.
    IReadOnlyList<LiveEdit>? SettleConflict(string shown, bool takeSaved);

    void JoinAgain();

    // Ends once the last typing went out, or after a few seconds without an answer.
    Task LeaveAsync();
}

public sealed partial class TableProSync
{
    // From what the last pass read, so it answers at once.
    public bool CanEditTogether(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        return CoreCall.Run(() => _service.CanEditTogether(vault));
    }

    // Saved is the query as the library has it, and text what the person has in the tab. Changed is called on the core's
    // thread when Take has something.
    public async Task<ILiveQuery> OpenLiveQueryAsync(string vault, string queryId, string saved, string text, Action changed)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentException.ThrowIfNullOrEmpty(queryId);
        ArgumentNullException.ThrowIfNull(saved);
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(changed);
        var listener = new LiveQueryWake(changed);
        return new LiveQuery(await CoreCall.RunAsync(
            () => _service.OpenLiveQuery(vault, queryId, saved, text, listener)).ConfigureAwait(false));
    }

    public async Task<IReadOnlyList<UnsentLiveText>> GetUnsentLiveTextsAsync() =>
        [.. (await CoreCall.RunAsync(() => _service.UnsentLiveTexts()).ConfigureAwait(false)).Select(Mapping.Unsent)];

    public Task DiscardLiveTextAsync(string vault, string queryId)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentException.ThrowIfNullOrEmpty(queryId);
        return CoreCall.RunAsync(() => _service.DiscardLiveText(vault, queryId));
    }

    // For the vault's owner and admins, after sync.live.snapshot. Everyone who has the query open goes on from the text in
    // their editor.
    public Task StartLiveQueryOverAsync(string vault, string queryId)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentException.ThrowIfNullOrEmpty(queryId);
        return CoreCall.RunAsync(() => _service.StartLiveQueryOver(vault, queryId));
    }
}

internal sealed class LiveQueryWake(Action changed) : Native.LiveQueryListener
{
    public void LiveQueryChanged() => changed();
}

internal sealed class LiveQuery(Native.VaultLiveQuery query) : ILiveQuery
{
    public string Attach() => query.Attach();

    public LiveState State => Mapping.State(query.State());

    public void Edited(IReadOnlyList<LiveEdit> edits, LiveUndoStep kind) =>
        _ = query.Edited(
            [.. edits.Select(Mapping.Edit)],
            kind == LiveUndoStep.Joined ? Native.LiveUndoStepTag.Joined : Native.LiveUndoStepTag.New);

    public void Selected(IReadOnlyList<LiveSelection> selections) => query.Selected(
        [.. selections.Select(selection => new Native.LiveSelectionInfo((uint)selection.Anchor, (uint)selection.Head))]);

    public IReadOnlyList<LiveEdit>? Undo() => query.Undo() is { } edits ? Mapping.Edits(edits) : null;

    public IReadOnlyList<LiveEdit>? Redo() => query.Redo() is { } edits ? Mapping.Edits(edits) : null;

    // The editor keeps a word still open in an input method out of its text.
    public LiveTaken Take() => Mapping.Taken(query.Take(null));

    public void Kept() => query.Kept();

    public void Decided() => query.Decided();

    public void SendAgain() => query.Resume();

    public void Saves(string text) => query.Saves(text);

    public Task SavedChangedAsync() => CoreCall.RunAsync(() => query.SavedChanged());

    public string? Conflict() => query.Conflict();

    public IReadOnlyList<LiveEdit>? SettleConflict(string shown, bool takeSaved) =>
        query.SettleConflict(shown, takeSaved) is { } edits ? Mapping.Edits(edits) : null;

    public void JoinAgain() => query.JoinAgain();

    public Task LeaveAsync() => CoreCall.RunAsync(() => query.Leave());

    public void Dispose() => query.Dispose();
}
