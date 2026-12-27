namespace TablePro.Interop;

// What an editor's connection held when it went: kinds only, so no name, value or SQL reaches a message.
public sealed record SessionLoss(bool InTransaction, IReadOnlyList<SessionStateKind> Kinds)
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
