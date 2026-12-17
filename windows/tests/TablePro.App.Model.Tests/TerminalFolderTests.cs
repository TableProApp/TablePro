namespace TablePro.App.Model.Tests;

public sealed class TerminalFolderTests
{
    [Fact]
    public async Task AFolderThatDoesNotAnswerIsNotWaitedFor()
    {
        using var release = new ManualResetEventSlim();
        var late = TerminalFolder.WithinAsync(
            () =>
            {
                release.Wait(TimeSpan.FromSeconds(30));
                return "/late";
            },
            TimeSpan.FromMilliseconds(50));

        Assert.Null(await late);
        release.Set();
        Assert.Equal("/here", await TerminalFolder.WithinAsync(() => "/here", TimeSpan.FromSeconds(30)));
    }
}
