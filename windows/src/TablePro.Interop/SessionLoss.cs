namespace TablePro.Interop;

// What an editor's connection held when it went: kinds only, so no name, value or SQL reaches a message.
// OutcomeUnknown: the server never answered, and it may have committed the transaction or run the write.
public sealed record SessionLoss(bool InTransaction, IReadOnlyList<SessionStateKind> Kinds, bool OutcomeUnknown = false)
{
    public bool HeldNothing => !InTransaction && Kinds.Count == 0;
}

public enum SessionStateKind
{
    TemporaryObjects,
    SessionSettings,
    UserVariables,
    PreparedStatements,
    HeldCursors,
    SessionLocks,
    Listeners,
}
