namespace TablePro.Interop.Tests;

public sealed class SchemaDiffTests
{
    [Fact]
    public async Task TheScriptMakesTheTargetsTablesLikeTheSources()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();
        await source.ExecuteAsync("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)");
        await source.ExecuteAsync("ALTER TABLE people ADD COLUMN email TEXT");
        await target.ExecuteAsync("CREATE TABLE obsolete (id INTEGER PRIMARY KEY)");

        var first = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);

        Assert.True(source.Session.ComparesSchemas);
        Assert.True(first.RequiresConfirmation);
        Assert.IsType<TableDiffStatus.OnlyInSource>(Diff(first, "notes").Status);
        Assert.IsType<TableDiffStatus.OnlyInTarget>(Diff(first, "obsolete").Status);
        Assert.Equal([new TableChange.ColumnAdded("email", "TEXT")], Diff(first, "people").Changes);
        var drop = Assert.Single(first.Steps, step => step.Action == SyncAction.Drop);
        Assert.Equal([new DestructiveChange.DropTable("obsolete")], drop.Destructive);

        await RunAsync(target, first.Script);

        var second = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);
        Assert.False(second.HasChanges);
        Assert.Empty(second.Script);
    }

    // SQLite makes a table again to change a column's type, and dropping the old one deletes what points to it unless
    // the script turns the foreign keys off first.
    [Fact]
    public async Task TheScriptKeepsTheRowsThatPointToATableItMakesAgain()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();
        foreach (var (database, type) in new[] { (source, "TEXT"), (target, "INTEGER") })
        {
            await database.ExecuteAsync($"CREATE TABLE parent (id INTEGER PRIMARY KEY, code {type})");
            await database.ExecuteAsync(
                "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent (id) ON DELETE CASCADE)");
        }

        await target.ExecuteAsync("INSERT INTO parent VALUES (1, 7)");
        await target.ExecuteAsync("INSERT INTO child VALUES (1, 1)");

        var comparison = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);
        Assert.Contains(
            comparison.Steps.SelectMany(step => step.Destructive), change => change is DestructiveChange.RebuildTable);
        await RunAsync(target, comparison.Script);

        using var run = target.Editor.Run("SELECT count(*) FROM child", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var rows = run.GetResultSet(0);
        Assert.Equal("1", rows?.GetCellText(0, 0));
    }

    [Theory]
    [InlineData(BatchErrorPolicy.StopScript)]
    [InlineData(BatchErrorPolicy.ContinueNextBatch)]
    public async Task AScriptThatFailsHalfwayKeepsEveryRow(BatchErrorPolicy policy)
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();
        await source.ExecuteAsync("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)");
        await target.ExecuteAsync("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)");
        await target.ExecuteAsync("INSERT INTO notes VALUES (1, NULL), (2, 'kept')");

        var comparison = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);
        Assert.True(comparison.ScriptUndoesItself);
        var plan = target.Session.PlanScript(comparison.Script);
        Assert.Contains(plan.Batches, planned => planned.Batch.Text.Contains("PRAGMA foreign_keys = OFF", StringComparison.Ordinal));
        using (var run = target.Editor.RunScript(
            [.. plan.Batches.Select(planned => planned.Batch)], policy, cancellationToken: cancellationToken))
        {
            var verdicts = new List<BatchVerdict>();
            await foreach (var happened in run.ReadEventsAsync(cancellationToken))
            {
                if (happened is ScriptEvent.Batch batch)
                {
                    verdicts.Add(batch.Verdict);
                }
            }

            Assert.Contains(BatchVerdict.Failed, verdicts);
        }

        if (policy == BatchErrorPolicy.StopScript)
        {
            await target.ExecuteAsync("ROLLBACK");
        }

        using var count = target.Editor.Run("SELECT count(*) FROM notes", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await count.Completion);
        using var rows = count.GetResultSet(0);
        Assert.Equal("2", rows?.GetCellText(0, 0));
    }

    [Fact]
    public async Task ATableThatIsAViewInTheSourceIsNotDropped()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();
        await source.ExecuteAsync("CREATE VIEW totals AS SELECT 1 AS n");
        await target.ExecuteAsync("CREATE TABLE totals (n INTEGER)");

        var comparison = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);

        Assert.Equal(new TableDiffStatus.OtherKind(InSource: true), Diff(comparison, "totals").Status);
        Assert.Empty(comparison.Steps);
    }

    [Fact]
    public async Task ANoteSaysWhatTheScriptLeavesDifferent()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();
        await source.ExecuteAsync("CREATE INDEX by_name ON people (name)");
        await target.ExecuteAsync("CREATE INDEX people_name ON people (name)");

        var comparison = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);

        Assert.Equal([new SchemaDiffNote.IndexNameDiffers("by_name", "people_name")], Diff(comparison, "people").Notes);
        Assert.False(comparison.HasChanges);
        Assert.Empty(comparison.Steps);
    }

    [Fact]
    public async Task CompareSchemasHonorsCancellation()
    {
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();
        using var cancel = new CancellationTokenSource();
        await cancel.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancel.Token));
    }

    private static TableDiffEntry Diff(SchemaComparison comparison, string table) =>
        Assert.Single(comparison.Tables, diff => (diff.Target ?? diff.Source)?.Name == table);

    // As Run All does in the editor tab the script opens in.
    private static async Task RunAsync(SqliteDatabase database, string script)
    {
        var plan = database.Session.PlanScript(script);
        using var run = database.Editor.RunScript(
            [.. plan.Batches.Select(planned => planned.Batch)],
            plan.Policy,
            cancellationToken: TestContext.Current.CancellationToken);
        await foreach (var happened in run.ReadEventsAsync(TestContext.Current.CancellationToken))
        {
            if (happened is ScriptEvent.Batch batch)
            {
                Assert.Equal(BatchVerdict.Completed, batch.Verdict);
            }
        }
    }
}
