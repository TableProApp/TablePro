using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    public static Native.ScriptBatch ScriptBatch(ScriptBatch batch) => new(
        batch.Text,
        checked((uint)Math.Max(batch.Repeat, 0)),
        checked((ulong)Math.Max(batch.ErrorBase, 0)),
        batch.Refused);

    public static Native.BatchErrorPolicyTag Policy(BatchErrorPolicy policy) => policy switch
    {
        BatchErrorPolicy.ContinueNextBatch => Native.BatchErrorPolicyTag.ContinueNextBatch,
        _ => Native.BatchErrorPolicyTag.StopScript,
    };

    public static ScriptPlan ScriptPlan(Native.ScriptPlanInfo plan) => new(
        [
            .. plan.Batches.Select(planned => new PlannedBatch(
                new ScriptBatch(
                    planned.Batch.Text,
                    checked((int)planned.Batch.Repeat),
                    checked((long)planned.Batch.ErrorBase),
                    planned.Batch.Refused),
                checked((int)planned.Start),
                checked((int)planned.End))),
        ],
        plan.Policy == Native.BatchErrorPolicyTag.ContinueNextBatch
            ? BatchErrorPolicy.ContinueNextBatch
            : BatchErrorPolicy.StopScript,
        [.. plan.Confirm],
        plan.Destructive,
        [
            .. plan.Warnings.Select(warning => new ScriptWarning(
                warning.Construct switch
                {
                    Native.OpenConstructTag.QuotedIdentifier => OpenConstruct.QuotedIdentifier,
                    Native.OpenConstructTag.BlockComment => OpenConstruct.BlockComment,
                    Native.OpenConstructTag.DollarQuoted => OpenConstruct.DollarQuoted,
                    _ => OpenConstruct.StringLiteral,
                },
                checked((int)warning.Start))),
        ]);

    public static ScriptEvent ScriptEvent(Native.ScriptRunEvent nativeEvent) => nativeEvent switch
    {
        Native.ScriptRunEvent.Batch batch => new ScriptEvent.Batch(
            Index(batch.BatchIndex),
            [.. batch.Entries.Select(Entry)],
            batch.Verdict switch
            {
                Native.VerdictTag.Completed => BatchVerdict.Completed,
                Native.VerdictTag.Failed => BatchVerdict.Failed,
                _ => BatchVerdict.Stopped,
            },
            Transaction(batch.Transaction),
            batch.Lost,
            TimeSpan.FromMilliseconds(batch.ElapsedMs)),
        Native.ScriptRunEvent.Finished finished =>
            new ScriptEvent.Finished(Transaction(finished.Transaction), finished.Lost, finished.LossTold),
        _ => throw new InvalidOperationException($"The core sent a script event this build does not know: {nativeEvent}"),
    };

    public static ScriptSummary ScriptSummary(Native.ScriptRunSummary summary) =>
        new(Transaction(summary.Transaction), summary.Lost, summary.LossTold);

    public static SessionLoss SessionLoss(bool inTransaction, IEnumerable<Native.SessionStateTag> kinds) =>
        new(inTransaction, StateKinds(kinds));

    public static IReadOnlyList<SessionStateKind> StateKinds(IEnumerable<Native.SessionStateTag> kinds) =>
        [.. kinds.Select(StateKind)];

    private static SessionStateKind StateKind(Native.SessionStateTag kind) => kind switch
    {
        Native.SessionStateTag.TemporaryObjects => SessionStateKind.TemporaryObjects,
        Native.SessionStateTag.SessionSettings => SessionStateKind.SessionSettings,
        Native.SessionStateTag.UserVariables => SessionStateKind.UserVariables,
        Native.SessionStateTag.PreparedStatements => SessionStateKind.PreparedStatements,
        Native.SessionStateTag.HeldCursors => SessionStateKind.HeldCursors,
        Native.SessionStateTag.SessionLocks => SessionStateKind.SessionLocks,
        Native.SessionStateTag.Listeners => SessionStateKind.Listeners,
        _ => throw new InvalidOperationException($"The core sent a session state this build does not know: {kind}"),
    };

    private static ScriptEntry Entry(Native.ScriptEntryInfo entry) => entry switch
    {
        Native.ScriptEntryInfo.ResultSet set => new ScriptEntry.ResultSet(
            Index(set.SetIndex),
            Count(set.Retained),
            set.TotalRows is { } total ? Count(total) : null,
            TruncationOf(set.Truncation),
            set.RunLimit is { } rows ? Count(rows) : null,
            set.SizeLimit is { } bytes ? Count(bytes) : null),
        Native.ScriptEntryInfo.Command command =>
            new ScriptEntry.Command(command.RowsAffected is { } affected ? Count(affected) : null),
        Native.ScriptEntryInfo.Notice notice => new ScriptEntry.Notice(notice.Severity, notice.Message, notice.Code),
        Native.ScriptEntryInfo.NoticeLimitReached limit => new ScriptEntry.NoticeLimitReached(Count(limit.Retained)),
        Native.ScriptEntryInfo.Failed failed => new ScriptEntry.Failed(
            Error(failed.Info),
            failed.ErrorChar is { } position ? Count(position) : null,
            failed.Lost
                ? SessionLoss(failed.InTransaction, failed.SessionState) with { OutcomeUnknown = failed.OutcomeUnknown }
                : null),
        Native.ScriptEntryInfo.TimedOut timedOut => new ScriptEntry.TimedOut(timedOut.ServerCancelled),
        Native.ScriptEntryInfo.Cancelled => new ScriptEntry.Cancelled(),
        _ => throw new InvalidOperationException($"The core sent a script entry this build does not know: {entry}"),
    };
}
