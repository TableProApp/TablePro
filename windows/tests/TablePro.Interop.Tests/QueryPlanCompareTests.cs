namespace TablePro.Interop.Tests;

public sealed class QueryPlanCompareTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-plan-compare-").FullName;
    private readonly TableProCore _core;

    public QueryPlanCompareTests()
    {
        _core = TableProCore.Create(new HostConfiguration("test", _directory), new MemorySecretStore());
    }

    public void Dispose()
    {
        _core.Dispose();
        try
        {
            Directory.Delete(_directory, recursive: true);
        }
        catch (IOException)
        {
            // The history database closes on the core's own threads, which can still hold it here on Windows.
        }
    }

    [Fact]
    public void CompareDetectsShapeChangeAndReturnsNullForUnparseableInput()
    {
        var diff = QueryPlans.Compare(
            "sqliteQueryPlan",
            "2\t0\t0\tSCAN people",
            "2\t0\t0\tSEARCH people USING INDEX idx_name (name=?)");

        Assert.NotNull(diff);
        Assert.IsType<PlanVerdict.ShapeChanged>(diff.Verdict);
        Assert.True(diff.HasChanges);
        Assert.Equal(2, diff.NodeChanges.Count);

        Assert.Null(QueryPlans.Compare("plainText", "a", "b"));
        Assert.Null(QueryPlans.Compare("postgresJson", "invalid", "[]"));
    }

    [Fact]
    public async Task AnEarlierPlanOfTheSameShapeIsFoundAndAClearedHistoryKeepsOnlyPinnedOnes()
    {
        const string scans = "3\t0\t0\tSCAN people\n8\t0\t0\tSCAN orders";
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var session = await OpenAsync(cancellationToken);
        using var history = await _core.OpenHistoryAsync(cancellationToken);
        var first = await history.RecordPlanSnapshotAsync(
            session, Capture("SELECT * FROM people, orders WHERE id = 1", scans, 0), cancellationToken);
        var second = await history.RecordPlanSnapshotAsync(
            session, Capture("select * from people, orders where id = 99", scans, 10), cancellationToken);
        Assert.NotNull(first);
        Assert.NotNull(second);

        async Task<IReadOnlyList<PlanSnapshotSummary>> ListedAsync(string? excluding) => await history.GetPlanSnapshotsAsync(
            session,
            new PlanSnapshotQuery(
                "SELECT * FROM people, orders WHERE id = 42", "shop.db", null, "estimated", "sqliteQueryPlan", excluding),
            limit: 50,
            cancellationToken);

        var earlier = Assert.Single(await ListedAsync(second));
        Assert.Equal((first, false, TimeSpan.FromMilliseconds(12)), (earlier.Id, earlier.IsPinned, earlier.ExecutionTime));
        Assert.Equal(scans, await history.GetPlanSnapshotRawTextAsync(first, cancellationToken));

        Assert.True(await history.SetPlanSnapshotPinnedAsync(first, true, cancellationToken));
        Assert.Equal([first, second], (await ListedAsync(null)).Select(plan => plan.Id));

        await history.ClearAsync(cancellationToken);
        Assert.Equal([first], (await ListedAsync(null)).Select(plan => plan.Id));

        await _core.Library.DeleteAsync(session.Id);
        for (var tries = 0; tries < 400 && (await ListedAsync(null)).Count > 0; tries++)
        {
            await Task.Delay(50, cancellationToken);
        }

        Assert.Empty(await ListedAsync(null));
    }

    [Fact]
    public async Task APlanOfAStatementWithASecretIsNotKept()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var session = await OpenAsync(cancellationToken);
        using var history = await _core.OpenHistoryAsync(cancellationToken);

        Assert.Null(await history.RecordPlanSnapshotAsync(
            session, Capture("ATTACH DATABASE 'x' AS other KEY 'sesame'", "2\t0\t0\tSCAN people", 0), cancellationToken));
    }

    // Saved, since a plan lives as long as its connection in the library.
    private async Task<DatabaseSession> OpenAsync(CancellationToken cancellationToken)
    {
        var path = Path.Combine(_directory, "shop.sqlite");
        await (await _core.OpenFileAsync(new FileOpenOptions(path, Create: true), cancellationToken)).DisposeAsync();
        var saved = await _core.Library.SaveAsync(
            new SavedConnection(null, "shop", "sqlite", string.Empty, 0, path, string.Empty, TlsSettings.Disabled),
            ConnectionSecrets.None);
        return await _core.ConnectAsync(saved.Id!.Value, cancellationToken: cancellationToken);
    }

    private static PlanSnapshotCapture Capture(string sql, string plan, int second) => new(
        sql,
        "shop.db",
        null,
        "estimated",
        "sqliteQueryPlan",
        plan,
        TimeSpan.FromMilliseconds(12),
        DateTimeOffset.UnixEpoch.AddSeconds(1_700_000_000 + second));
}
