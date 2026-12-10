using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ScriptLogTests
{
    private const string Text = "select 1;\nselect 2;\nselect 3";

    private static readonly PlannedBatch[] Batches =
    [
        new(new ScriptBatch("select 1"), 0, 8),
        new(new ScriptBatch("select 2", ErrorBase: 10), 10, 18),
        new(new ScriptBatch("select 3", ErrorBase: 20), 20, 28),
    ];

    [Fact]
    public void ABatchTheRunNeverReachedIsListedAsNotRunOnceItFinishes()
    {
        var log = new ScriptLog(Text, Batches, []);
        var failure = new ScriptEntry.Failed(Errors.Of("query.syntax"), ErrorChar: 13, Lost: false, InTransaction: false);

        log.Apply(FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1)), out _);
        log.Apply(FakeScriptRun.Batch(1, BatchVerdict.Failed, failure), out _);
        Assert.Null(log.Outcome);
        log.Apply(FakeScriptRun.Finished(), out _);

        Assert.Equal(
            [ScriptLineKind.Rows, ScriptLineKind.Failed, ScriptLineKind.NotRun],
            log.Lines.Select(line => line.Kind));
        Assert.Equal(2, log.Lines[2].Batch);
        Assert.Equal(new QueryOutcome.Failed(failure.Error), log.Outcome);
        Assert.Equal(1, log.FirstToShow);
        Assert.Equal(13, log.ErrorOffset(log.Lines[1]));
        Assert.Equal("select 2", log.Statement(1));
    }

    [Fact]
    public void AStopBeforeAnyFailureIsACancel()
    {
        var log = new ScriptLog(Text, Batches, []);

        log.Apply(FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.Command(2)), out _);
        log.Apply(FakeScriptRun.Batch(1, BatchVerdict.Stopped, new ScriptEntry.Cancelled()), out _);
        log.Apply(FakeScriptRun.Finished(), out _);

        Assert.IsType<QueryOutcome.Cancelled>(log.Outcome);
        Assert.Equal(2L, log.RowsAffected);
        Assert.Equal(0, log.FirstToShow);
    }

    [Fact]
    public void ATimeoutFailsTheRunAsATimeout()
    {
        var log = new ScriptLog(Text, Batches, []);

        log.Apply(FakeScriptRun.Batch(0, BatchVerdict.Stopped, new ScriptEntry.TimedOut(ServerCancelled: true)), out _);
        log.Apply(FakeScriptRun.Finished(), out _);

        Assert.Equal(new QueryOutcome.TimedOut(true), log.Outcome);
    }

    [Fact]
    public void ARunWhereEveryBatchRanCompletesInTheBatchesTime()
    {
        var log = new ScriptLog(Text, Batches, []);

        for (var index = 0; index < Batches.Length; index++)
        {
            log.Apply(FakeScriptRun.Batch(index, BatchVerdict.Completed, FakeScriptRun.Rows(index, index + 1)), out _);
        }

        log.Apply(FakeScriptRun.Finished(TransactionState.InTransaction), out _);

        Assert.Equal(new QueryOutcome.Completed(TimeSpan.FromMilliseconds(15)), log.Outcome);
        Assert.Equal(3, log.ResultSetCount);
        Assert.Equal(1L, log.RowCount);
        Assert.Null(log.RowsAffected);
        Assert.Equal(TransactionState.InTransaction, log.Transaction);
        Assert.Equal(0, log.FirstToShow);
    }

    [Fact]
    public void AWarningComesFirstWithTheLineItsConstructOpensOn()
    {
        var log = new ScriptLog(Text, Batches, [new ScriptWarning(OpenConstruct.StringLiteral, 21)]);

        var warning = Assert.Single(log.Lines);
        Assert.Equal(ScriptLineKind.Warning, warning.Kind);
        Assert.Null(warning.Batch);
        Assert.Equal(3, warning.WarningLine);
    }

    [Fact]
    public void TheKeptLimitLetsTheOldestSetGoAndSaysWhich()
    {
        var log = new ScriptLog(Text, Batches, [], kept: 2);

        log.Apply(FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1), FakeScriptRun.Rows(1, 1)), out var none);
        log.Apply(FakeScriptRun.Batch(1, BatchVerdict.Completed, FakeScriptRun.Rows(2, 1)), out var released);

        Assert.Empty(none);
        Assert.Equal<int>([0], released);
        Assert.True(log.Lines[0].Released);
        Assert.False(log.Lines[2].Released);
        Assert.Equal(0, log.LineOf(0));
        Assert.Equal(2, log.LineOf(2));
        Assert.Null(log.LineOf(7));
        // The grid that showed the first set moves to the newest one still held.
        Assert.Equal(2, log.NewestHeld);
    }

    // A GO batch reports its sets together, so the limit can let the first go before any is shown.
    [Fact]
    public void TheLineShownFirstIsOneTheRunStillHolds()
    {
        var log = new ScriptLog(Text, Batches, [], kept: 1);

        log.Apply(
            FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1), FakeScriptRun.Rows(1, 2)),
            out var released);
        log.Apply(FakeScriptRun.Batch(1, BatchVerdict.Completed, new ScriptEntry.Command(1)), out _);
        log.Apply(FakeScriptRun.Finished(), out _);

        Assert.Equal<int>([0], released);
        Assert.Equal(1, log.FirstToShow);
    }

    // The driver read every row, and the script's own budget kept none of them.
    [Fact]
    public void ASetTheRunsLimitCutIsCut()
    {
        var log = new ScriptLog(Text, Batches, []);
        log.Apply(
            FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.ResultSet(0, 0, 1, Truncation.Complete, 100_000, null)),
            out _);

        var result = ScriptLog.Result(log.Lines[0], [new ResultColumn("one", "INTEGER", ValueKind.Integer)]);

        Assert.True(result.Truncated);
        Assert.False(ScriptLog.IsCut(FakeScriptRun.Rows(1, 3)));
    }

    [Fact]
    public void TheFirstHeldResultIsFoundAmongTheNewLines()
    {
        var log = new ScriptLog(Text, Batches, [], kept: 1);

        var commands = log.Apply(FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.Command(1)), out _);
        var noneYet = log.FirstHeldFrom(commands);
        var rows = log.Apply(
            FakeScriptRun.Batch(1, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1), FakeScriptRun.Rows(1, 1)),
            out _);

        Assert.Null(noneYet);
        Assert.Equal(2, log.FirstHeldFrom(rows));
        Assert.Equal(1, log.LineOf(0));
    }

    [Fact]
    public void NothingIsHeldBeforeAnyRowsCome()
    {
        var log = new ScriptLog(Text, Batches, [], kept: 1);

        log.Apply(FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.Command(1)), out _);

        Assert.Null(log.NewestHeld);
    }

    [Fact]
    public void APreviewIsOneLineCutAtSixtyCharacters()
    {
        Assert.Equal("select * from t where a = 1", ScriptLog.Preview("select *\n  from t\n\twhere a = 1"));
        var preview = ScriptLog.Preview("select " + new string('x', 80));
        Assert.Equal(61, preview.Length);
        Assert.EndsWith("…", preview, StringComparison.Ordinal);
    }

    [Fact]
    public void AResultLineGivesTheCountsTheCoreReported()
    {
        var log = new ScriptLog(Text, Batches, []);
        log.Apply(
            FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.ResultSet(4, 10, 25, Truncation.ReadPastLimit, null, null)),
            out _);

        var result = ScriptLog.Result(log.Lines[0], [new ResultColumn("id", "INTEGER", ValueKind.Integer)]);

        Assert.Equal(4, result.SetIndex);
        Assert.Equal(10L, result.Rows);
        Assert.Equal(25L, result.TotalRows);
        Assert.True(result.Truncated);
        Assert.False(result.StoppedOnServer);
    }
}
