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
    public async Task PlanSnapshotsMatchBySqlShapeAndPersistPins()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var session = await _core.OpenFileAsync(
            new FileOpenOptions(Path.Combine(_directory, "shop.sqlite"), Create: true),
            cancellationToken);
        using var history = await _core.OpenHistoryAsync(cancellationToken);
        var variant = new PlanVariantKey.Declared("estimated");

        var firstId = await history.RecordPlanSnapshotAsync(
            session,
            new PlanSnapshotCapture(
                "SELECT * FROM people WHERE id = 1",
                "shop.db",
                null,
                variant,
                "sqliteQueryPlan",
                "2\t0\t0\tSCAN people",
                TimeSpan.FromMilliseconds(12),
                DateTimeOffset.FromUnixTimeSeconds(1_700_000_000)),
            cancellationToken);
        var secondId = await history.RecordPlanSnapshotAsync(
            session,
            new PlanSnapshotCapture(
                "select * from people where id = 99",
                "shop.db",
                null,
                variant,
                "sqliteQueryPlan",
                "2\t0\t0\tSEARCH people USING INDEX idx_id (id=?)",
                TimeSpan.FromMilliseconds(2),
                DateTimeOffset.FromUnixTimeSeconds(1_700_000_010)),
            cancellationToken);

        Assert.NotNull(firstId);
        Assert.NotNull(secondId);

        var earlier = await history.GetPlanSnapshotsAsync(
            session,
            new PlanSnapshotQuery(
                "SELECT * FROM people WHERE id = 42",
                "shop.db",
                null,
                variant,
                "sqliteQueryPlan",
                secondId),
            limit: 50,
            cancellationToken);

        var only = Assert.Single(earlier);
        Assert.Equal(firstId, only.Id);
        Assert.False(only.IsPinned);

        Assert.True(await history.SetPlanSnapshotPinnedAsync(firstId, true, cancellationToken));
        var raw = await history.GetPlanSnapshotRawTextAsync(firstId, cancellationToken);
        Assert.Equal("2\t0\t0\tSCAN people", raw);
    }
}
