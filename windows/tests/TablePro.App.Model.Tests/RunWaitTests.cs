namespace TablePro.App.Model.Tests;

public sealed class RunWaitTests
{
    private readonly ManualClock _clock = new();

    [Fact]
    public void ARunShowsOnlyAfterASecond()
    {
        var wait = new RunWait(_clock);
        Assert.Null(wait.Left);

        using var run = wait.Begin();
        _clock.Advance(TimeSpan.FromMilliseconds(999));
        Assert.False(wait.Shows);
        Assert.Equal(TimeSpan.FromMilliseconds(1), wait.Left);

        _clock.Advance(TimeSpan.FromMilliseconds(1));
        Assert.True(wait.Shows);
        _clock.Advance(TimeSpan.FromMinutes(1));
        Assert.True(wait.Shows);
    }

    [Fact]
    public async Task ARunThatThrowsStopsWaiting()
    {
        var wait = new RunWait(_clock);

        async Task RunAsync()
        {
            using var run = wait.Begin();
            _clock.Advance(RunWait.Delay);
            Assert.True(wait.Shows);
            await Task.Yield();
            throw new InvalidOperationException();
        }

        await Assert.ThrowsAsync<InvalidOperationException>(RunAsync);
        Assert.False(wait.Shows);
        Assert.Null(wait.Left);
    }

    [Fact]
    public void ResultsOnScreenEndTheWaitOnce()
    {
        var wait = new RunWait(_clock);
        var changes = 0;
        wait.Changed += (_, _) => changes++;

        var run = wait.Begin();
        wait.End();
        run.Dispose();
        wait.End();

        Assert.Equal(2, changes);
        _clock.Advance(RunWait.Delay);
        Assert.False(wait.Shows);
    }

    [Fact]
    public void AnEarlierRunsEndLeavesTheNextOneWaiting()
    {
        var wait = new RunWait(_clock);
        var first = wait.Begin();
        _clock.Advance(RunWait.Delay);
        using var second = wait.Begin();

        first.Dispose();

        Assert.Equal(RunWait.Delay, wait.Left);
        _clock.Advance(RunWait.Delay);
        Assert.True(wait.Shows);
    }

    private sealed class ManualClock : TimeProvider
    {
        private long _milliseconds;

        public override long TimestampFrequency => 1000;

        public override long GetTimestamp() => _milliseconds;

        public void Advance(TimeSpan by) => _milliseconds += (long)by.TotalMilliseconds;
    }
}
