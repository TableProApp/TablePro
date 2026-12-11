namespace TablePro.Interop.Tests;

// Run All through the public wrapper against a real SQLite file: the core's plan, its run and its events.
public sealed class ScriptRunTests
{
    private const string Endless =
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c";

    private static async Task<List<ScriptEvent>> ReadAsync(ScriptRun run)
    {
        var events = new List<ScriptEvent>();
        await foreach (var scriptEvent in run.ReadEventsAsync(TestContext.Current.CancellationToken))
        {
            events.Add(scriptEvent);
        }

        return events;
    }

    private static ScriptRun Run(SqliteDatabase db, string sql, BatchErrorPolicy? policy = null)
    {
        var plan = db.Session.PlanScript(sql);
        return db.Editor.RunScript(
            [.. plan.Batches.Select(planned => planned.Batch)],
            policy ?? plan.Policy,
            cancellationToken: TestContext.Current.CancellationToken);
    }

    [Fact]
    public async Task ThePlanSplitsEachStatementWithWhereItSitsInTheText()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        const string sql = "SELECT 'Zoë 👋';\n  SELECT name FROM people;\nSELECT 'open";

        var plan = db.Session.PlanScript(sql);

        Assert.Equal<string>(
            ["SELECT 'Zoë 👋'", "SELECT name FROM people", "SELECT 'open"],
            [.. plan.Batches.Select(planned => planned.Batch.Text)]);
        foreach (var planned in plan.Batches)
        {
            Assert.Equal(planned.Batch.Text, sql[planned.Start..planned.End]);
            // The server counts characters, which the emoji is one of.
            Assert.Equal(CodePoints(sql[..planned.Start]), planned.Batch.ErrorBase);
        }

        Assert.Equal(BatchErrorPolicy.StopScript, plan.Policy);
        var warning = Assert.Single(plan.Warnings);
        Assert.Equal(OpenConstruct.StringLiteral, warning.Construct);
        Assert.Equal(sql.LastIndexOf('\''), warning.Start);
    }

    [Fact]
    public async Task EachBatchReportsItsRowsAndItsSetReadsWhileTheRunIsHeld()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        using var run = Run(db, "SELECT id FROM people ORDER BY id; UPDATE people SET note = 'x' WHERE id = 1; SELECT name FROM people");

        var events = await ReadAsync(run);
        var summary = await run.Completion;

        var batches = events.OfType<ScriptEvent.Batch>().ToList();
        Assert.Equal<int>([0, 1, 2], [.. batches.Select(batch => batch.BatchIndex)]);
        Assert.All(batches, batch => Assert.Equal(BatchVerdict.Completed, batch.Verdict));
        var ids = Assert.IsType<ScriptEntry.ResultSet>(Assert.Single(batches[0].Entries));
        Assert.Equal(SqliteDatabase.PeopleRows, ids.Retained);
        Assert.Equal(1L, Assert.IsType<ScriptEntry.Command>(Assert.Single(batches[1].Entries)).RowsAffected);
        var names = Assert.IsType<ScriptEntry.ResultSet>(Assert.Single(batches[2].Entries));
        Assert.IsType<ScriptEvent.Finished>(events[^1]);
        Assert.Equal(TransactionState.Idle, summary.Transaction);
        Assert.False(summary.Lost);

        using var set = run.GetResultSet(names.SetIndex);
        Assert.NotNull(set);
        Assert.Equal(SqliteDatabase.PeopleRows, set.RowCount);
        Assert.Equal("Ada", set.GetCellText(0, 0));
        Assert.Equal("name", Assert.Single(set.GetColumns()).Name);
    }

    [Fact]
    public async Task StopTheScriptHaltsAfterAFailureWordedByItsCode()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        const string sql = "SELECT 1; SELECT missing FROM nope; SELECT 2";
        using var run = Run(db, sql);

        var batches = (await ReadAsync(run)).OfType<ScriptEvent.Batch>().ToList();

        Assert.Equal(2, batches.Count);
        Assert.Equal(BatchVerdict.Failed, batches[1].Verdict);
        var failed = Assert.IsType<ScriptEntry.Failed>(Assert.Single(batches[1].Entries));
        Assert.False(string.IsNullOrEmpty(failed.Error.Code));
        Assert.False(failed.Lost);
    }

    [Fact]
    public async Task GoingOnRunsEveryBatchPastAFailure()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        using var run = Run(db, "SELECT 1; SELECT missing FROM nope; SELECT 2", BatchErrorPolicy.ContinueNextBatch);

        var batches = (await ReadAsync(run)).OfType<ScriptEvent.Batch>().ToList();

        Assert.Equal(
            [BatchVerdict.Completed, BatchVerdict.Failed, BatchVerdict.Completed],
            batches.Select(batch => batch.Verdict));
    }

    [Fact]
    public async Task AReadOnlyFileRunsTheReadsAndReportsTheWriteKeptBackWithoutSendingIt()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var session = await db.Core.OpenFileAsync(
            new FileOpenOptions(db.Path, ReadOnly: true), cancellationToken: cancellationToken);
        await using var editor = await session.OpenEditorAsync(cancellationToken: cancellationToken);

        var plan = session.PlanScript("SELECT 1; DELETE FROM people; SELECT count(*) FROM people");
        using var run = editor.RunScript(
            [.. plan.Batches.Select(planned => planned.Batch)],
            BatchErrorPolicy.ContinueNextBatch,
            cancellationToken: TestContext.Current.CancellationToken);
        var batches = (await ReadAsync(run)).OfType<ScriptEvent.Batch>().ToList();
        var count = Assert.IsType<ScriptEntry.ResultSet>(Assert.Single(batches[2].Entries));
        using var rows = run.GetResultSet(count.SetIndex);

        Assert.Equal<bool>([false, true, false], [.. plan.Batches.Select(planned => planned.Batch.Refused)]);
        Assert.Empty(plan.Confirm);
        Assert.Equal(BatchVerdict.Failed, batches[1].Verdict);
        Assert.IsType<ScriptEntry.Failed>(Assert.Single(batches[1].Entries));
        Assert.Equal("3", rows?.GetCellText(0, 0));
    }

    [Fact]
    public async Task ATokenStopsTheBatchOnTheEngineAndSendsNoneAfterIt()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        using var cancel = new CancellationTokenSource(TimeSpan.FromMilliseconds(200));
        var plan = db.Session.PlanScript($"SELECT 1; {Endless}; SELECT 2");
        using var run = db.Editor.RunScript(
            [.. plan.Batches.Select(planned => planned.Batch)],
            BatchErrorPolicy.ContinueNextBatch,
            cancellationToken: cancel.Token);

        var batches = (await ReadAsync(run)).OfType<ScriptEvent.Batch>().ToList();

        Assert.Equal(2, batches.Count);
        Assert.Equal(BatchVerdict.Stopped, batches[1].Verdict);
        // The set the statement started is listed before the stop that ended it.
        Assert.IsType<ScriptEntry.Cancelled>(batches[1].Entries[^1]);
        await db.ExecuteAsync("SELECT 1");
    }

    [Fact]
    public async Task ASetTheRunLetGoOfIsNoLongerGiven()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        using var run = Run(db, "SELECT 1; SELECT 2");
        var first = Assert.IsType<ScriptEntry.ResultSet>(
            (await ReadAsync(run)).OfType<ScriptEvent.Batch>().First().Entries[0]);

        run.ReleaseSet(first.SetIndex);

        Assert.Null(run.GetResultSet(first.SetIndex));
    }

    [Fact]
    public async Task EventsArriveOnTheReadingThread()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        using var ui = new UiThread();
        var threads = new List<bool>();

        await ui.RunAsync(async () =>
        {
            using var run = Run(db, "SELECT 1; SELECT 2");
            await foreach (var _ in run.ReadEventsAsync(TestContext.Current.CancellationToken))
            {
                threads.Add(ui.IsCurrent);
            }
        });

        Assert.Equal(3, threads.Count);
        Assert.All(threads, Assert.True);
    }

    [Fact]
    public async Task DisposingTheRunStopsItAndEndsItsWait()
    {
        await using var db = await SqliteDatabase.CreateAsync();
        var run = Run(db, $"{Endless}; SELECT 2");
        var completion = run.Completion;
        await Task.Delay(100, TestContext.Current.CancellationToken);

        run.Dispose();

        await completion.WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);
        await db.ExecuteAsync("SELECT 1");
    }

    private static long CodePoints(string text) => text.EnumerateRunes().Count();
}
