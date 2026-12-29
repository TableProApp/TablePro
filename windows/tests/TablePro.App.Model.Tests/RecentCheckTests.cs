namespace TablePro.App.Model.Tests;

public sealed class RecentCheckTests
{
    [Fact]
    public async Task ACheckShowsUntilItsOwnMinuteEnds()
    {
        var minutes = new Queue<TaskCompletionSource>([new(), new()]);
        var (first, second) = (minutes.First(), minutes.Last());
        var changes = 0;
        var check = new RecentCheck(() => changes++, () => minutes.Dequeue().Task);

        var earlier = check.ShowAsync();
        Assert.True(check.IsShown);
        check.Clear();
        Assert.False(check.IsShown);

        var later = check.ShowAsync();
        first.SetResult();
        await earlier;
        Assert.True(check.IsShown);

        second.SetResult();
        await later;
        Assert.False(check.IsShown);
        Assert.Equal(3, changes);
    }
}
