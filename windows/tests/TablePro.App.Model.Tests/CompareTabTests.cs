using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class CompareTabTests
{
    private static readonly SchemaComparison Nothing = new([], [], [], string.Empty, ScriptUndoesItself: false, HasChanges: false, RequiresConfirmation: false);

    private readonly FakeCompareView _view = new();
    private readonly CompareTab _tab;

    public CompareTabTests()
    {
        _tab = new CompareTab(new FakeSession(), _view, "Compare schemas");
    }

    [Fact]
    public async Task AComparisonIsKeptUntilAChoiceChanges()
    {
        await _tab.CompareAsync(_ => Task.FromResult(Nothing));

        Assert.Same(Nothing, _tab.Comparison);
        Assert.False(_tab.IsRunning);
        Assert.Equal<string>(["reading", "compared"], _view.Shown);

        _tab.Forget();

        Assert.Null(_tab.Comparison);
    }

    [Fact]
    public async Task AChoiceChangedWhileItReadsDropsTheAnswer()
    {
        var answer = new TaskCompletionSource<SchemaComparison>();
        var comparing = _tab.CompareAsync(_ => answer.Task);

        _tab.Forget();
        answer.SetResult(Nothing);
        await comparing;

        Assert.Null(_tab.Comparison);
        Assert.False(_tab.IsRunning);
        Assert.Equal<string>(["reading"], _view.Shown);
    }

    [Fact]
    public async Task StopEndsTheReadAndSaysSo()
    {
        var comparing = _tab.CompareAsync(Forever);
        Assert.True(_tab.IsRunning);

        _tab.Stop();
        await comparing;

        Assert.False(_tab.IsRunning);
        Assert.Equal<string>(["reading", "stopped"], _view.Shown);
    }

    [Theory]
    [InlineData("schema_diff.source", UnreadableSide.Source)]
    [InlineData("schema_diff.target", UnreadableSide.Target)]
    [InlineData("driver.query", null)]
    public void AFailedReadNamesItsSide(string outermost, UnreadableSide? side)
    {
        var failure = new CoreError("driver.query", [outermost, "driver.query"], "worded", null, null);

        Assert.Equal(side, CompareRows.FailedSide(failure));
    }

    [Fact]
    public async Task AFailureSaysWhy()
    {
        await _tab.CompareAsync(_ => throw new TableProException(Errors.Of("schema_diff.engine_mismatch")));

        Assert.Equal<string>(["reading", "failed schema_diff.engine_mismatch"], _view.Shown);
        Assert.Null(_tab.Comparison);
    }

    [Fact]
    public async Task ASourceThatClosedIsSaidAndNotThrown()
    {
        await _tab.CompareAsync(_ => throw new ObjectDisposedException("session"));

        Assert.Equal<string>(["reading", "source closed"], _view.Shown);
        Assert.False(_tab.IsRunning);
        Assert.Null(_tab.Comparison);
    }

    [Fact]
    public async Task AClosedTabShowsNothingMore()
    {
        var comparing = _tab.CompareAsync(Forever);

        await _tab.CloseAsync();
        await comparing;

        Assert.Equal<string>(["reading"], _view.Shown);
    }

    [Fact]
    public void ACompareTabIsNeverWrittenToTheSession()
    {
        var (tabs, _) = SessionTabs.Persisted([_tab.Snapshot()], 0);

        Assert.Empty(tabs);
    }

    private static async Task<SchemaComparison> Forever(CancellationToken cancellationToken)
    {
        await Task.Delay(Timeout.Infinite, cancellationToken);
        return Nothing;
    }

    private sealed class FakeCompareView : ICompareTabView
    {
        public List<string> Shown { get; } = [];

        public void ShowReading() => Shown.Add("reading");

        public void ShowComparison(SchemaComparison comparison) => Shown.Add("compared");

        public void ShowStopped() => Shown.Add("stopped");

        public void ShowFailure(CoreError failure) => Shown.Add($"failed {failure.Code}");

        public void ShowSourceClosed() => Shown.Add("source closed");
    }
}
