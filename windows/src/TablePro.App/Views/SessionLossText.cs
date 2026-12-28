using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// An editor connection is never opened again behind the user's back, so a lost one says what went with it.
internal static class SessionLossText
{
    // In place of a run, which waits until the tab has said what it lost.
    public static string Stopped(SessionLoss loss) => loss switch
    {
        { Kinds.Count: 0 } => Strings.Get("TransactionLost"),
        { InTransaction: true } => Strings.Format("TransactionAndStateLost", Names(loss.Kinds)),
        _ => Strings.Format("SessionStateLost", Names(loss.Kinds)),
    };

    // In place of the first run after a move that takes a new connection.
    public static string Left(string database, IReadOnlyList<SessionStateKind> kinds) =>
        Strings.Format("SessionStateLeft", database, Names(kinds));

    // After the error of the run that lost it.
    public static string After(CoreError failure, SessionLoss loss)
    {
        if (loss.OutcomeUnknown)
        {
            return Strings.Format(
                loss.InTransaction ? "ScriptLineCommitUnknown" : "ScriptLineWriteUnknown",
                After(failure, loss with { InTransaction = false, OutcomeUnknown = false }));
        }
        var error = Strings.Error(failure);
        return loss switch
        {
            { HeldNothing: true } => Strings.Format("ScriptLineLost", error),
            { Kinds.Count: 0 } => Strings.Format("ScriptLineLostInTransaction", error),
            { InTransaction: true } => Strings.Format("ScriptLineLostTransactionAndState", error, Names(loss.Kinds)),
            _ => Strings.Format("ScriptLineLostState", error, Names(loss.Kinds)),
        };
    }

    private static string Names(IReadOnlyList<SessionStateKind> kinds) => Strings.List(kinds.Select(Name));

    private static string Name(SessionStateKind kind) => Strings.Get(kind switch
    {
        SessionStateKind.TemporaryObjects => "SessionStateTemporaryTables",
        SessionStateKind.SessionSettings => "SessionStateSettings",
        SessionStateKind.UserVariables => "SessionStateVariables",
        SessionStateKind.PreparedStatements => "SessionStatePrepared",
        SessionStateKind.HeldCursors => "SessionStateCursors",
        SessionStateKind.SessionLocks => "SessionStateLocks",
        _ => "SessionStateListeners",
    });
}
