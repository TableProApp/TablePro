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
