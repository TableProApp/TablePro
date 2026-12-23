namespace TablePro.App.Model.Tests;

public sealed class WorkspaceActivityTests
{
    [Fact]
    public void OneRunAtATime()
    {
        var activity = new WorkspaceActivity();
        var changes = 0;
        activity.Changed += (_, _) => changes++;

        var first = activity.TryBegin();
        Assert.NotNull(first);
        Assert.Null(activity.TryBegin());

        first.Dispose();
        first.Dispose();

        Assert.False(activity.IsBusy);
        Assert.Equal(2, changes);
    }

    [Fact]
    public void AnEndedRunDoesNotEndTheNextOne()
    {
        var activity = new WorkspaceActivity();
        var first = activity.TryBegin()!;
        first.Dispose();
        using var second = activity.TryBegin();

        first.Dispose();

        Assert.True(activity.IsBusy);
    }

    [Fact]
    public void CancelStopsTheRunAndItsTokenOutlivesIt()
    {
        var activity = new WorkspaceActivity();
        activity.Cancel();
        var run = activity.TryBegin()!;

        activity.Cancel();
        run.Dispose();

        Assert.True(run.Token.IsCancellationRequested);
    }
}
