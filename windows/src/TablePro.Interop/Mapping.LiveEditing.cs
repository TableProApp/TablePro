using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    // An insert can end in half of a surrogate pair, which a char array keeps and UTF-8 would not.
    public static Native.LiveEditInfo Edit(LiveEdit edit) =>
        new((uint)edit.At, (uint)edit.Delete, [.. edit.Insert.Select(unit => (ushort)unit)]);

    public static IReadOnlyList<LiveEdit> Edits(IEnumerable<Native.LiveEditInfo> edits) =>
    [
        .. edits.Select(edit => new LiveEdit(
            checked((int)edit.At),
            checked((int)edit.Delete),
            string.Concat(edit.Insert.Select(unit => (char)unit)))),
    ];

    public static LiveTaken Taken(Native.LiveTakenInfo taken) => new(
        [.. taken.Steps.Select(step => Edits(step.Edits))],
        taken.Mine,
        taken.ChangedWhileAway,
        taken.UnderOlderKey,
        State(taken.State));

    public static LiveState State(Native.LiveStateInfo state) => new(Phase(state.Phase))
    {
        Unsent = state.Unsent,
        TooLong = state.TooLong,
        SendingStopped = state.SendingStopped,
        Undecided = state.Undecided,
        Unconfirmed = state.Unconfirmed,
        Conflict = state.Conflict,
        NotStored = state.NotStored,
        CanUndo = state.CanUndo,
        CanRedo = state.CanRedo,
        People = [.. state.People.Select(Person)],
    };

    public static UnsentLiveText Unsent(Native.UnsentLiveTextInfo unsent) => new(
        unsent.Vault,
        unsent.QueryId,
        unsent.Text,
        unsent.Blocked switch
        {
            null => null,
            Native.LiveTextBlockInfo.VaultLost => LiveTextBlock.VaultLost,
            Native.LiveTextBlockInfo.ReadOnly => LiveTextBlock.ReadOnly,
            Native.LiveTextBlockInfo.QueryDeleted => LiveTextBlock.QueryDeleted,
            _ => LiveTextBlock.TurnedOff,
        });

    private static LivePhase Phase(Native.LivePhaseInfo phase) => phase switch
    {
        Native.LivePhaseInfo.Together => new LivePhase.Together(),
        Native.LivePhaseInfo.CatchingUp => new LivePhase.CatchingUp(),
        Native.LivePhaseInfo.Offline => new LivePhase.Offline(),
        Native.LivePhaseInfo.WaitingForKey => new LivePhase.WaitingForKey(),
        Native.LivePhaseInfo.Stopped stopped => new LivePhase.Stopped(stopped.Code, stopped.CanJoinAgain),
        _ => throw new ArgumentOutOfRangeException(nameof(phase), phase, null),
    };

    private static LivePerson Person(Native.LivePersonInfo person) => new(
        person.Account,
        person.Session,
        person.Color,
        [
            .. person.Selections.Select(selection => new LiveSelection(
                checked((int)selection.Anchor),
                checked((int)selection.Head))),
        ],
        person.Uncompared);
}
