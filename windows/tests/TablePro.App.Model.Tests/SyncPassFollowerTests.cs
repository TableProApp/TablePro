using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SyncPassFollowerTests
{
    private static readonly DateTimeOffset Noon = new(2026, 12, 31, 12, 0, 0, TimeSpan.Zero);

    private readonly FakeSyncEngine _engine = new();
    private readonly SyncPassFollower _follower;
    private Func<Task<string?>> _read = () => Task.FromResult<string?>("one");
    private int _reads;
    private int _library;
    private int _history;

    public SyncPassFollowerTests()
    {
        _follower = new SyncPassFollower(
            () => _engine.Status.LastPass,
            () =>
            {
                _reads++;
                return _read();
            },
            () => _library++,
            () => _history++);
    }

    private Task PassAsync(int minute, string? problem = null)
    {
        _engine.Status = _engine.Status with { LastPass = Noon.AddMinutes(minute), Problem = problem };
        _follower.Follow();
        return _follower.Reading;
    }

    [Fact]
    public async Task TheLibraryIsShownAgainOnlyAfterAPassThatChangedIt()
    {
        _follower.Follow();
        var beforeAPass = _reads;
        await PassAsync(1);
        await PassAsync(2);
        var unchanged = _library;
        _read = () => Task.FromResult<string?>("two");
        await PassAsync(3);

        Assert.Equal(0, beforeAPass);
        Assert.Equal(1, unchanged);
        Assert.Equal(2, _library);
        Assert.Equal(3, _history);
    }

    [Fact]
    public async Task ASignalWithoutANewPassReadsNothing()
    {
        await PassAsync(1);
        _engine.Status = _engine.Status with { Phase = SyncPhase.Syncing };
        _follower.Follow();
        await _follower.Reading;

        Assert.Equal((1, 1), (_reads, _history));
    }

    // The pull is in the stores by then, whatever became of the push after it.
    [Fact]
    public async Task APassThatFailedIsFollowedToo()
    {
        await PassAsync(1, problem: "sync.rate_limited");

        Assert.Equal((1, 1), (_library, _history));
    }

    [Fact]
    public async Task APassThatEndsDuringAReadIsReadOnceItIsDone()
    {
        var first = new TaskCompletionSource<string?>();
        _read = () => first.Task;
        _ = PassAsync(1);
        _ = PassAsync(2);
        _ = PassAsync(3);
        var during = _reads;
        _read = () => Task.FromResult<string?>("two");
        first.SetResult("one");
        await _follower.Reading;

        Assert.Equal(1, during);
        Assert.Equal((2, 2), (_reads, _library));
    }

    [Fact]
    public async Task AReadThatFailedLeavesTheLibraryToTheNextPass()
    {
        _read = () => Task.FromException<string?>(new TableProException(SyncErrors.Of("storage.busy")));
        await PassAsync(1);
        var failed = _library;
        _read = () => Task.FromResult<string?>("one");
        await PassAsync(2);

        Assert.Equal((0, 1), (failed, _library));
    }
}
