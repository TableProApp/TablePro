namespace TablePro.App.Model.Tests;

public sealed class ResultTabsTests
{
    private static ResultTabEntry Entry(string label, bool pinned = false, bool comparable = true) =>
        new(Guid.NewGuid(), label, $"SELECT '{label}'", pinned, comparable);

    [Fact]
    public void ReplaceUnpinnedKeepsPinnedEntriesFirstAndPreservesActivePinnedOnEmptyRun()
    {
        var strip = new ResultTabStrip();
        var first = Entry("Result 1");
        var second = Entry("Result 2");
        strip.ReplaceUnpinned([first, second]);
        Assert.True(strip.TogglePin(first.Id));
        Assert.True(strip.Select(first.Id));

        var third = Entry("Result 3");
        var removed = strip.ReplaceUnpinned([third]);

        Assert.Single(removed);
        Assert.Equal(second.Id, removed[0].Id);
        Assert.Equal([first.Id, third.Id], strip.Entries.Select(entry => entry.Id));
        Assert.True(strip.Entries[0].IsPinned);
        Assert.False(strip.Entries[0].FromCurrentRun);
        Assert.True(strip.Entries[1].FromCurrentRun);
        Assert.Equal(third.Id, strip.ActiveId);

        Assert.True(strip.Select(first.Id));
        strip.ReplaceUnpinned([]);
        Assert.Equal([first.Id], strip.Entries.Select(entry => entry.Id));
        Assert.Equal(first.Id, strip.ActiveId);
    }

    [Fact]
    public void CloseRefusesPinnedAndCloseOthersKeepsPinned()
    {
        var strip = new ResultTabStrip();
        var a = Entry("A");
        var b = Entry("B");
        var c = Entry("C");
        strip.ReplaceUnpinned([a, b, c]);
        strip.TogglePin(a.Id);

        Assert.False(strip.CanClose(a.Id));
        Assert.Null(strip.Close(a.Id));
        Assert.True(strip.CanClose(b.Id));

        var closed = strip.CloseOthers(b.Id);
        Assert.Equal([c.Id], closed.Select(entry => entry.Id));
        Assert.Equal([a.Id, b.Id], strip.Entries.Select(entry => entry.Id));
        Assert.Equal(b.Id, strip.ActiveId);
    }

    [Fact]
    public void DisplayLabelsDisambiguateDuplicatesAndInlineCapStopsAtSix()
    {
        var strip = new ResultTabStrip();
        var r1 = Entry("Result 1");
        strip.ReplaceUnpinned([r1]);
        Assert.False(strip.OffersInlineTabs);

        strip.TogglePin(r1.Id);
        strip.ReplaceUnpinned([Entry("Result 1"), Entry("Result 2")]);
        Assert.True(strip.OffersInlineTabs);
        Assert.Equal(["Result 1", "Result 1 (2)", "Result 2"], strip.DisplayLabels());

        strip.ReplaceUnpinned(Enumerable.Range(1, 6).Select(i => Entry($"R{i}")).ToList());
        Assert.False(strip.OffersInlineTabs);
    }
}
