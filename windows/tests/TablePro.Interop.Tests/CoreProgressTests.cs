namespace TablePro.Interop.Tests;

public sealed class CoreProgressTests
{
    [Fact]
    public async Task WorkThatEndsRightAfterAReadStillReportsWhereItEnded()
    {
        var work = new TaskCompletionSource<string>();
        var counter = 2L;
        var progress = new Collector();

        var result = await CoreProgress.FollowAsync(
            work.Task,
            () =>
            {
                var read = counter;
                counter = 3;
                work.TrySetResult("done");
                return read;
            },
            progress);

        Assert.Equal("done", result);
        Assert.Equal<long>([2, 3], progress.Reports);
    }

    [Fact]
    public async Task WorkThatEndedBeforeTheFirstReadReportsOnce()
    {
        var progress = new Collector();

        await CoreProgress.FollowAsync(Task.FromResult("done"), () => 3L, progress);

        Assert.Equal<long>([3], progress.Reports);
    }

    private sealed class Collector : IProgress<long>
    {
        public List<long> Reports { get; } = [];

        public void Report(long value) => Reports.Add(value);
    }
}
