namespace TablePro.Interop.Tests;

public sealed class SchemaDiffTests
{
    [Fact]
    public async Task ComparingTwoSqliteDatabasesReportsDiffAndScriptConverges()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var source = await SqliteDatabase.CreateAsync();
        await using var target = await SqliteDatabase.CreateAsync();

        await source.ExecuteAsync("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)");
        await source.ExecuteAsync("ALTER TABLE people ADD COLUMN email TEXT");
        await target.ExecuteAsync("CREATE TABLE obsolete (id INTEGER PRIMARY KEY)");

        var first = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);

        Assert.True(first.HasChanges);
        Assert.True(first.RequiresConfirmation);
        Assert.Contains(first.Tables, t => t.Source?.Name == "notes" && t.Status is TableDiffStatus.OnlyInSource);
        Assert.Contains(first.Tables, t => t.Target?.Name == "obsolete" && t.Status is TableDiffStatus.OnlyInTarget);
        Assert.Contains(first.Tables, t => t.Source?.Name == "people" && t.Status is TableDiffStatus.Differs);
        Assert.NotEmpty(first.Script);

        foreach (var step in first.Steps)
        {
            foreach (var sql in step.Statements)
            {
                await target.ExecuteAsync(sql);
            }
        }

        var second = await source.Session.CompareSchemasAsync(target.Session, cancellationToken: cancellationToken);
        Assert.False(second.HasChanges);
        Assert.Empty(second.Steps);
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
}
