using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class DeletedConnectionCleanupTests
{
    private static readonly Guid Shop = Guid.NewGuid();

    private static Task Fails(Guid id) =>
        Task.FromException(new TableProException(new CoreError("storage.io", ["storage.io"], "storage.io", null, null)));

    [Fact]
    public async Task SavedQueriesAndPlansAlwaysGoAndTheHistoryOnlyWhenAsked()
    {
        List<string> ran = [];
        Task Saved(Guid id)
        {
            ran.Add($"saved {id == Shop}");
            return Task.CompletedTask;
        }

        Task History(Guid id)
        {
            ran.Add($"history {id == Shop}");
            return Task.CompletedTask;
        }

        Task Plans(Guid id)
        {
            ran.Add($"plans {id == Shop}");
            return Task.CompletedTask;
        }

        var cleanup = new DeletedConnectionCleanup();
        await cleanup.PurgeAsync(Shop, deleteHistory: false, Saved, History, Plans, _ => true);
        await cleanup.PurgeAsync(Shop, deleteHistory: true, Saved, History, Plans, _ => true);

        Assert.Equal(["saved True", "plans True", "saved True", "history True"], ran);
        Assert.True(cleanup.IsClean);
    }

    [Fact]
    public async Task AStoreThatDidNotOpenIsCountedNotSkipped()
    {
        var cleanup = new DeletedConnectionCleanup();

        await cleanup.PurgeAsync(Shop, deleteHistory: false, null, null, null, _ => true);
        await cleanup.PurgeAsync(Guid.NewGuid(), deleteHistory: true, null, null, null, _ => true);

        Assert.False(cleanup.IsClean);
        Assert.Equal((2, 1), (cleanup.SavedQueriesKept, cleanup.HistoryKept));
    }

    [Fact]
    public async Task AFailedStepIsCountedAndTheNextStepStillRuns()
    {
        var history = 0;
        var cleanup = new DeletedConnectionCleanup();

        await cleanup.PurgeAsync(
            Shop,
            deleteHistory: true,
            Fails,
            _ =>
            {
                history++;
                return Task.CompletedTask;
            },
            Fails,
            _ => true);
        await cleanup.PurgeAsync(Shop, deleteHistory: true, _ => Task.CompletedTask, Fails, Fails, _ => false);

        Assert.Equal(1, history);
        Assert.Equal((1, 1, 1), (cleanup.SavedQueriesKept, cleanup.HistoryKept, cleanup.TablesKept));
    }

    [Fact]
    public async Task ADeletionElsewhereTakesThePlansAndStaysListedUntilAllIsGone()
    {
        List<Guid> plans = [];
        var told = 0;
        Task Plans(Guid id)
        {
            plans.Add(id);
            return Task.CompletedTask;
        }

        Task Forget(IReadOnlyList<Guid> ids)
        {
            told++;
            return Task.CompletedTask;
        }

        await DeletedConnectionCleanup.PurgeElsewhereAsync([Shop], Fails, tablesForgotten: true, Forget);
        await DeletedConnectionCleanup.PurgeElsewhereAsync([Shop], null, tablesForgotten: true, Forget);
        await DeletedConnectionCleanup.PurgeElsewhereAsync([Shop], Plans, tablesForgotten: false, Forget);
        Assert.Equal(0, told);

        await DeletedConnectionCleanup.PurgeElsewhereAsync([Shop], Plans, tablesForgotten: true, Forget);

        Assert.Equal([Shop, Shop], plans);
        Assert.Equal(1, told);
    }
}
