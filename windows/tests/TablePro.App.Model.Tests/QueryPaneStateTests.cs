namespace TablePro.App.Model.Tests;

public sealed class QueryPaneStateTests
{
    [Fact]
    public void ARebuildBeforeTheLastOneSettledKeepsWhatThatOneStillHadToPutBack()
    {
        var pending = new QueryTreeState("a", new HashSet<string> { "a", "b" }, true, 40);

        var emptied = new QueryTreeState(null, new HashSet<string>(), false, 0).Over(pending);
        var changed = new QueryTreeState("c", new HashSet<string> { "c" }, false).Over(pending);

        Assert.Equal(("a", true), (emptied.Selected, emptied.HasFocus));
        Assert.Equal(40, emptied.Offset);
        Assert.Equal(["a", "b"], emptied.Checked.Order());
        Assert.Equal("c", changed.Selected);
        Assert.Equal(["a", "b", "c"], changed.Checked.Order());
        Assert.Same(changed, changed.Over(null));
    }

    [Fact]
    public async Task OfSeveralAskedTogetherOnlyTheFirstIs()
    {
        var question = new OneQuestion();
        var answer = new TaskCompletionSource<bool>();
        var asked = 0;
        Task<bool> Ask()
        {
            asked++;
            return answer.Task;
        }

        var first = question.AskAsync(Ask);
        Assert.False(await question.AskAsync(Ask));
        answer.SetResult(true);

        Assert.True(await first);
        Assert.True(await question.AskAsync(Ask));
        Assert.Equal(2, asked);
    }
}
