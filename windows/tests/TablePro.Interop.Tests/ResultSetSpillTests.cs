namespace TablePro.Interop.Tests;

public sealed class ResultSetSpillTests
{
    [Fact]
    public async Task SpillMovesRowsOffHeapAndReadsThemBackIntact()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        using var run = database.Editor.Run(
            "SELECT id, name FROM people ORDER BY id",
            cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("The read held no set.");

        var before = Enumerable.Range(0, (int)set.RowCount)
            .Select(row => (set.GetCellText(row, 0), set.GetCellText(row, 1)))
            .ToList();
        var cacheDir = Path.Combine(Path.GetDirectoryName(database.Path)!, "spill");
        Directory.CreateDirectory(cacheDir);

        Assert.False(set.IsSpilled);
        Assert.True(set.HeldBytes > 0);
        Assert.True(set.Spill(cacheDir));
        Assert.True(set.IsSpilled);
        Assert.Equal(0, set.HeldBytes);

        var after = Enumerable.Range(0, (int)set.RowCount)
            .Select(row => (set.GetCellText(row, 0), set.GetCellText(row, 1)))
            .ToList();
        Assert.Equal(before, after);
    }
}
