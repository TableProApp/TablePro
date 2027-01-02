using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryTabScriptTests
{
    private const string Script = "select 1;\nselect bad;\nselect 3";

    private readonly FakeSession _session = new();
    private readonly FakeQueryView _view = new() { WholeText = Script };
    private readonly FakeResults _results = new();
    private readonly FakeHistoryRecorder _history = new();
    private readonly FakeResultEditView _edits = new();
    private AppSettings _settings = new();
    private readonly QueryTab _tab;

    public QueryTabScriptTests()
    {
        _session.Plan = Planned;
        _tab = new QueryTab(
            "Query 1",
            _session,
            _view,
            _results,
            DataModel.Relational,
            () => _settings,
            _history,
            resultEdits: _edits);
    }

    [Fact]
    public async Task RunAllSendsEachBatchUnderTheEnginesPolicyAndListsEachResult()
    {
        _session.Scripted = (_, _) => new FakeScriptRun(
        [
            FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1)),
            FakeScriptRun.Batch(1, BatchVerdict.Completed, new ScriptEntry.Command(4)),
            FakeScriptRun.Batch(2, BatchVerdict.Completed, FakeScriptRun.Rows(1, 3)),
            FakeScriptRun.Finished(),
        ]);

        await _tab.RunAsync();

        var editor = Assert.Single(_session.Editors);
        Assert.Empty(editor.Runs);
        var (batches, policy) = Assert.Single(editor.Scripts);
        Assert.Equal<string>(["select 1", "select bad", "select 3"], [.. batches.Select(batch => batch.Text)]);
        Assert.Equal(BatchErrorPolicy.StopScript, policy);
        Assert.Equal<string>(["script"], _results.Shown);
        var log = Assert.IsType<ScriptLog>(_results.Log);
        Assert.Equal(
            [ScriptLineKind.Rows, ScriptLineKind.Command, ScriptLineKind.Rows],
            log.Lines.Select(line => line.Kind));
        Assert.Equal(2, _results.ResultSetCount);
        Assert.Equal(4L, _results.RowsAffected);
        Assert.IsType<QueryOutcome.Completed>(_results.Outcome);
        Assert.Null(_tab.LastFailure);
        Assert.Null(_tab.LastStatement);
    }

    [Theory]
    [InlineData(ScriptErrorPolicy.EngineDefault, BatchErrorPolicy.ContinueNextBatch, BatchErrorPolicy.ContinueNextBatch)]
    [InlineData(ScriptErrorPolicy.EngineDefault, BatchErrorPolicy.StopScript, BatchErrorPolicy.StopScript)]
    [InlineData(ScriptErrorPolicy.Stop, BatchErrorPolicy.ContinueNextBatch, BatchErrorPolicy.StopScript)]
    [InlineData(ScriptErrorPolicy.Continue, BatchErrorPolicy.StopScript, BatchErrorPolicy.ContinueNextBatch)]
    public async Task TheSettingPicksThePolicyOverTheEnginesOwn(
        ScriptErrorPolicy setting, BatchErrorPolicy engine, BatchErrorPolicy sent)
    {
        _settings = new AppSettings { ScriptErrorPolicy = setting };
        _session.Plan = sql => Planned(sql) with { Policy = engine };

        await _tab.RunAsync();

        Assert.Equal(sent, Assert.Single(Assert.Single(_session.Editors).Scripts).Policy);
    }

    [Fact]
    public async Task ASelectionRunsAsOneRunAsBefore()
    {
        _view.SelectedText = "select 1;\nselect bad";
        _view.SelectedTextStart = 0;

        await _tab.RunAsync();

        var editor = Assert.Single(_session.Editors);
        Assert.Equal<string>(["select 1;\nselect bad"], editor.Runs);
        Assert.Empty(editor.Scripts);
        Assert.Equal(0, _session.Plans);
    }

    [Fact]
    public async Task RunStatementRunsTheCaretsStatementAsBefore()
    {
        _session.Statement = (_, _) => new Range(0, 8);

        await _tab.RunStatementAsync();

        var editor = Assert.Single(_session.Editors);
        Assert.Equal<string>(["select 1"], editor.Runs);
        Assert.Empty(editor.Scripts);
    }

    [Fact]
    public async Task AWholeTextOfOneStatementRunsAsOneRunSoItsRowsStillSortAndEdit()
    {
        _view.WholeText = "select * from Artist";
        _session.Plan = sql => new ScriptPlan(
            [new PlannedBatch(new ScriptBatch(sql), 0, sql.Length)], BatchErrorPolicy.StopScript, [], false, []);

        await _tab.RunAsync();

        var editor = Assert.Single(_session.Editors);
        Assert.Equal<string>(["select * from Artist"], editor.Runs);
        Assert.Empty(editor.Scripts);
        Assert.Equal("select * from Artist", _tab.LastStatement);
    }

    [Fact]
    public async Task OneBatchSentSeveralTimesRunsAsAScript()
    {
        _view.WholeText = "insert into t default values\nGO 3";
        _session.Plan = _ => new ScriptPlan(
            [new PlannedBatch(new ScriptBatch("insert into t default values", Repeat: 3), 0, 28)],
            BatchErrorPolicy.ContinueNextBatch,
            [],
            false,
            []);

        await _tab.RunAsync();

        var editor = Assert.Single(_session.Editors);
        Assert.Empty(editor.Runs);
        Assert.Equal(3, Assert.Single(Assert.Single(editor.Scripts).Batches).Repeat);
    }

    [Fact]
    public async Task AScriptSafeModeKeepsBackWholeOpensNothingAndSaysSo()
    {
        _session.Plan = sql => Refusing(Planned(sql), [0, 1, 2]);

        await _tab.RunAsync();

        Assert.Empty(_session.Editors);
        Assert.Contains("refused", _view.Shown);
        Assert.Empty(_results.Shown);
    }

    [Fact]
    public async Task AScriptWithSomeWritesKeptBackSendsEveryBatchWithThoseMarked()
    {
        _session.Plan = sql => Refusing(Planned(sql), [1]);

        await _tab.RunAsync();

        var (batches, _) = Assert.Single(Assert.Single(_session.Editors).Scripts);
        Assert.Equal<bool>([false, true, false], [.. batches.Select(batch => batch.Refused)]);
        Assert.DoesNotContain("refused", _view.Shown);
    }

    [Fact]
    public async Task TheWritesToAskAboutAreAskedOnceAndADeclineRunsNothing()
    {
        RunGate? asked = null;
        _session.Plan = sql => Planned(sql) with { Confirm = ["delete from t"], Destructive = true };
        _view.Confirm = gate =>
        {
            asked = gate;
            return Task.FromResult(false);
        };

        await _tab.RunAsync();

        Assert.NotNull(asked);
        Assert.Equal<string>(["delete from t"], asked.Confirm);
        Assert.True(asked.Destructive);
        Assert.False(asked.Refused);
        Assert.Empty(_session.Editors);
    }

    [Fact]
    public async Task AFailedBatchFailsTheRunGoesToItsErrorAndOffersItsOwnTextToFix()
    {
        var error = Errors.Of("query.syntax");
        _session.Scripted = (_, _) => new FakeScriptRun(
        [
            FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1)),
            FakeScriptRun.Batch(1, BatchVerdict.Failed, new ScriptEntry.Failed(error, ErrorChar: 17)),
            FakeScriptRun.Finished(),
        ]);

        await _tab.RunAsync();

        Assert.Equal(new QueryOutcome.Failed(error), _results.Outcome);
        // "select bad" starts at 10, and the server put the error at its eighth character.
        Assert.Contains("error at 17", _view.Shown);
        Assert.Equal(new RunFailure("select bad", "worded query.syntax"), _tab.LastFailure);
        var log = Assert.IsType<ScriptLog>(_results.Log);
        Assert.Equal(ScriptLineKind.NotRun, log.Lines[^1].Kind);
        Assert.Equal(1, log.FirstToShow);
        var run = Assert.Single(_history.Runs);
        Assert.Equal(Script, run.Sql);
        Assert.Equal(new HistoryOutcome.Failed("worded query.syntax"), run.Outcome);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task AScriptThatLostTheConnectionStopsTheNextRunOnlyWhenItsLinesDidNotSaySo(bool told)
    {
        var loss = new SessionLoss(true, [SessionStateKind.UserVariables]);
        var reading = new Gate();
        ScriptEntry entry = told
            ? new ScriptEntry.Failed(Errors.Of("driver.connection_lost"), null, loss)
            : new ScriptEntry.TimedOut(false);
        _session.Scripted = (_, _) => new FakeScriptRun(
        [
            FakeScriptRun.Batch(0, told ? BatchVerdict.Failed : BatchVerdict.Stopped, entry),
            new ScriptEvent.Finished(TransactionState.Unknown, Lost: true, LossTold: told),
        ])
        {
            Reading = reading,
        };
        var running = _tab.RunAsync();
        await reading.Reached;
        Assert.Single(_session.Editors).Loss = loss;
        reading.Open();
        await running;
        _session.Scripted = (_, _) => FakeScriptRun.Commands(3);

        await _tab.RunAsync();

        Assert.Equal(told ? 2 : 1, _session.Editors.Count);
        Assert.Equal(!told, _view.Shown.Contains("stopped, lost transaction UserVariables"));
    }

    [Fact]
    public async Task StopCancelsTheScriptAndTheCloseLetsItGoOnce()
    {
        var reading = new Gate();
        var script = FakeScriptRun.Commands(3);
        script.Reading = reading;
        _session.Scripted = (_, _) => script;

        var running = _tab.RunAsync();
        await reading.Reached;
        _tab.Stop();
        await _tab.CloseAsync();
        await running;

        Assert.True(script.Cancels >= 1);
        Assert.Equal(1, script.Disposals);
    }

    [Fact]
    public async Task TheNextRunLetsGoOfTheScriptBeforeItStarts()
    {
        var script = FakeScriptRun.Commands(3);
        _session.Scripted = (_, _) => script;
        await _tab.RunAsync();

        _view.SelectedText = "select 1";
        await _tab.RunAsync();

        Assert.Equal(1, script.Disposals);
    }

    [Fact]
    public async Task ResultsKeptPerRunLetsTheOldestSetsGo()
    {
        _settings = new AppSettings { ResultSetsKeptPerRun = 1 };
        var script = new FakeScriptRun(
        [
            FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1)),
            FakeScriptRun.Batch(1, BatchVerdict.Completed, FakeScriptRun.Rows(1, 2)),
            FakeScriptRun.Batch(2, BatchVerdict.Completed, FakeScriptRun.Rows(2, 3)),
            FakeScriptRun.Finished(),
        ]);
        _session.Scripted = (_, _) => script;

        await _tab.RunAsync();

        Assert.Equal<int>([0, 1], script.Released);
        var log = Assert.IsType<ScriptLog>(_results.Log);
        Assert.Equal<bool>([true, true, false], [.. log.Lines.Select(line => line.Released)]);
    }

    [Fact]
    public async Task AScriptsRowsAreNotEditedOnTheirOwn()
    {
        _session.Scripted = (_, _) => new FakeScriptRun(
        [
            FakeScriptRun.Batch(0, BatchVerdict.Completed, FakeScriptRun.Rows(0, 1)),
            FakeScriptRun.Batch(1, BatchVerdict.Completed, new ScriptEntry.Command(null)),
            FakeScriptRun.Batch(2, BatchVerdict.Completed, new ScriptEntry.Command(null)),
            FakeScriptRun.Finished(),
        ]);

        await _tab.RunAsync();

        Assert.False(_tab.CanEditResult);
        Assert.Equal(new EditRefusal.ResultBlocked(ResultEditBlock.Script), _tab.StartEdit(0, 0, out _));
        Assert.Empty(_session.ResultEditorOpens);
    }

    [Fact]
    public async Task AHeldTransactionFollowsTheScriptsFinish()
    {
        _session.Scripted = (_, _) => new FakeScriptRun(
        [
            FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.Command(null)),
            FakeScriptRun.Batch(1, BatchVerdict.Completed, new ScriptEntry.Command(1)),
            FakeScriptRun.Batch(2, BatchVerdict.Completed, new ScriptEntry.Command(1)),
            FakeScriptRun.Finished(TransactionState.InTransaction),
        ]);

        await _tab.RunAsync();

        Assert.Equal(TransactionState.InTransaction, _tab.Transaction);
        Assert.Contains("transaction InTransaction", _view.Shown);
    }

    [Theory]
    [InlineData(ScriptErrorPolicy.EngineDefault)]
    [InlineData(ScriptErrorPolicy.Stop)]
    [InlineData(ScriptErrorPolicy.Continue)]
    public async Task AComparesScriptStopsAtTheFirstErrorAndLeavesTheTabAsItWas(ScriptErrorPolicy setting)
    {
        _settings = new AppSettings { ScriptErrorPolicy = setting };
        _view.WholeText = "PRAGMA foreign_keys = OFF;BEGIN;insert bad;DROP TABLE t;COMMIT;PRAGMA foreign_keys = ON";
        _session.Scripted = (batches, _) => batches.Count == 3
            ? FakeScriptRun.Commands(3)
            : new FakeScriptRun(
            [
                FakeScriptRun.Batch(0, BatchVerdict.Completed, new ScriptEntry.Command(0)),
                FakeScriptRun.Batch(1, BatchVerdict.Completed, new ScriptEntry.Command(0)),
                FakeScriptRun.Batch(2, BatchVerdict.Failed, new ScriptEntry.Failed(Errors.Of("driver.constraint"), ErrorChar: null)),
                FakeScriptRun.Finished(TransactionState.InTransaction),
            ]);
        _session.Changes = _ => true;
        var changes = 0;
        var tab = ComparesTab();
        tab.CatalogChanged += (_, _) => changes++;

        await tab.RunAsync();

        Assert.Equal(0, changes);
        var (script, undo) = _session.Editors.Single().Scripts switch
        {
            [var first, var second] => (first, second),
            var others => throw new InvalidOperationException($"{others.Count} scripts ran"),
        };
        Assert.Equal(BatchErrorPolicy.StopScript, script.Policy);
        Assert.Equal<string>(
            ["ROLLBACK", "PRAGMA foreign_keys = ON", "PRAGMA legacy_alter_table = OFF"],
            [.. undo.Batches.Select(batch => batch.Text)]);
        Assert.Equal(BatchErrorPolicy.ContinueNextBatch, undo.Policy);
        Assert.Equal(TransactionState.Idle, tab.Transaction);
        Assert.Contains("script undone", _view.Shown);
        Assert.NotNull(tab.LastFailure);
        Assert.True(tab.Snapshot().StopsAtError);
    }

    [Theory]
    [InlineData(BatchVerdict.Failed, BatchVerdict.Completed, BatchVerdict.Completed, TransactionState.Idle, "script undone")]
    [InlineData(BatchVerdict.Completed, BatchVerdict.Failed, BatchVerdict.Completed, TransactionState.Idle, "script not undone")]
    [InlineData(BatchVerdict.Completed, BatchVerdict.Completed, BatchVerdict.Failed, TransactionState.Idle, "script not undone")]
    [InlineData(BatchVerdict.Failed, BatchVerdict.Completed, BatchVerdict.Completed, TransactionState.InTransaction, "script not undone")]
    public async Task ATabSaysWhenItsConnectionIsNotAsItWas(
        BatchVerdict rollback, BatchVerdict keys, BatchVerdict alter, TransactionState left, string said)
    {
        _view.WholeText = "PRAGMA foreign_keys = OFF;BEGIN;insert bad;COMMIT;PRAGMA foreign_keys = ON";
        _session.Scripted = (batches, _) => batches.Count == 3
            ? new FakeScriptRun(
            [
                FakeScriptRun.Batch(0, rollback),
                FakeScriptRun.Batch(1, keys),
                FakeScriptRun.Batch(2, alter),
                FakeScriptRun.Finished(left),
            ])
            : new FakeScriptRun(
            [
                FakeScriptRun.Batch(2, BatchVerdict.Failed, new ScriptEntry.Failed(Errors.Of("driver.constraint"), ErrorChar: null)),
                FakeScriptRun.Finished(TransactionState.InTransaction),
            ]);
        var tab = ComparesTab();

        await tab.RunAsync();

        Assert.Equal(said, Assert.Single(_view.Shown, shown => shown.EndsWith("undone", StringComparison.Ordinal)));
        Assert.Equal(left, tab.Transaction);
    }

    [Fact]
    public async Task AComparesScriptThatEndsWellIsNotUndone()
    {
        _view.WholeText = "PRAGMA foreign_keys = OFF;BEGIN;COMMIT;PRAGMA foreign_keys = ON";
        _session.Scripted = (batches, _) => FakeScriptRun.Commands(batches.Count);

        var tab = ComparesTab();
        _session.Changes = _ => true;
        var changes = 0;
        tab.CatalogChanged += (_, _) => changes++;
        await tab.RunAsync();

        Assert.Single(Assert.Single(_session.Editors).Scripts);
        Assert.DoesNotContain("script undone", _view.Shown);
        Assert.Equal(1, changes);
    }

    [Theory]
    [InlineData("PRAGMA foreign_keys = OFF;BEGIN;COMMIT;PRAGMA foreign_keys = ON")]
    [InlineData("SET XACT_ABORT ON;\n\nBEGIN TRY\n\nBEGIN TRANSACTION;\n\nEND CATCH;")]
    public async Task AComparesScriptIsNotSentIntoAnOpenTransaction(string script)
    {
        _view.WholeText = "insert into t values (1);select 1";
        _session.Scripted = (_, _) => new FakeScriptRun([FakeScriptRun.Finished(TransactionState.InTransaction)]);
        var tab = ComparesTab();
        await tab.RunAsync();

        _view.WholeText = script;
        await tab.RunAsync();

        Assert.Single(Assert.Single(_session.Editors).Scripts);
        Assert.Contains("transaction open", _view.Shown);
        Assert.DoesNotContain("script undone", _view.Shown);
        Assert.Equal(TransactionState.InTransaction, tab.Transaction);
    }

    private QueryTab ComparesTab() => new(
        "Query 1", _session, _view, _results, DataModel.Relational, () => _settings, _history, resultEdits: _edits, stopsAtError: true);

    private static ScriptPlan Planned(string sql)
    {
        var batches = new List<PlannedBatch>();
        var start = 0;
        foreach (var piece in sql.Split(';'))
        {
            var lead = piece.Length - piece.TrimStart().Length;
            var text = piece.Trim();
            batches.Add(new PlannedBatch(new ScriptBatch(text, ErrorBase: start + lead), start + lead, start + lead + text.Length));
            start += piece.Length + 1;
        }

        return new ScriptPlan(batches, BatchErrorPolicy.StopScript, [], false, []);
    }

    private static ScriptPlan Refusing(ScriptPlan plan, int[] refused) => plan with
    {
        Batches =
        [
            .. plan.Batches.Select((planned, index) =>
                refused.Contains(index) ? planned with { Batch = planned.Batch with { Refused = true } } : planned),
        ],
    };
}
