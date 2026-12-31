using System.Collections.ObjectModel;
using System.Collections.Specialized;
using TablePro.App.Model;

namespace TablePro.App.Model.Tests;

public sealed class RowMergeTests
{
    [Fact]
    public void RowsThatStayAreTheSameOnesAndShowWhatIsNew()
    {
        var shown = Rows("a", "b", "c");
        Row[] before = [.. shown];

        RowMerge.Into(shown, [new Row("new"), new Row("a"), new Row("c", "renamed")], []);

        Assert.Equal(["new", "a", "c"], shown.Select(row => row.RowKey));
        Assert.Same(before[0], shown[1]);
        Assert.Same(before[2], shown[2]);
        Assert.Equal("renamed", before[2].Text);
    }

    [Fact]
    public void NothingNewRaisesNoChange()
    {
        var shown = Rows("a", "b");
        shown.CollectionChanged += (_, _) => Assert.Fail("the rows changed");

        RowMerge.Into(shown, Rows("a", "b"), []);
    }

    [Theory]
    [InlineData("a")]
    [InlineData("b")]
    [InlineData("c")]
    [InlineData("d")]
    public void ThePinnedRowNeverLeavesTheList(string pinned)
    {
        var shown = Rows("a", "b", "c", "d");
        shown.CollectionChanged += (_, change) =>
        {
            Assert.True(change.Action is NotifyCollectionChangedAction.Add or NotifyCollectionChangedAction.Remove);
            Assert.DoesNotContain(change.OldItems?.OfType<Row>() ?? [], row => row.RowKey == pinned);
        };

        RowMerge.Into(shown, Rows("d", "x", "c", "b", "a"), [pinned]);

        Assert.Equal(["d", "x", "c", "b", "a"], shown.Select(row => row.RowKey));
    }

    [Fact]
    public void EveryOrderComesOutAsRead()
    {
        var random = new Random(7);
        for (var round = 0; round < 500; round++)
        {
            var shown = Rows(Some(random));
            var next = Some(random);
            string[] pinned = shown.Count == 0 ? [] : [shown[random.Next(shown.Count)].RowKey];
            var kept = shown.FirstOrDefault(row => pinned.Contains(row.RowKey) && next.Contains(row.RowKey));
            var left = false;
            shown.CollectionChanged += (_, change) => left |= kept is not null && change.OldItems?.Contains(kept) == true;

            RowMerge.Into(shown, Rows(next), pinned);

            Assert.Equal(next, shown.Select(row => row.RowKey));
            Assert.False(left);
        }

        static string[] Some(Random random) =>
            [.. Enumerable.Range(0, 9).Where(_ => random.Next(3) > 0).OrderBy(_ => random.Next()).Select(each => $"{each}")];
    }

    [Fact]
    public void ARowUnderAFolderThatMovedAroundItStays()
    {
        var shown = new ObservableCollection<Row> { new("f") { Children = { new("a"), new("b") } }, new("g") };
        var focused = shown[0].Children[1];

        RowMerge.Into(shown, [new("g"), new("f") { Children = { new("b"), new("new"), new("a") } }], ["f", "b"]);

        Assert.Equal(["g", "f"], shown.Select(row => row.RowKey));
        Assert.Equal(["b", "new", "a"], shown[1].Children.Select(row => row.RowKey));
        Assert.Same(focused, shown[1].Children[0]);
    }

    [Theory]
    [InlineData("b", "a,b,c", "b")]
    [InlineData("b", "a,c", "c")]
    [InlineData("b", "a,d", "d")]
    [InlineData("d", "a,b", "b")]
    [InlineData("b", "", null)]
    public void TheFocusOfARowThatGoesTakesTheNextOneBesideIt(string focused, string next, string? expected)
    {
        var shown = Rows("a", "b", "c", "d");
        var path = RowMerge.PathTo(shown, row => row.RowKey == focused);

        var stays = RowMerge.Neighbor(shown, Rows(next.Split(',', StringSplitOptions.RemoveEmptyEntries)), path);

        Assert.Equal(expected, stays.Count == 0 ? null : stays[^1].RowKey);
    }

    [Fact]
    public void TheFocusOfTheLastRowInAFolderTakesTheFolder()
    {
        var shown = new ObservableCollection<Row> { new("f") { Children = { new("a") } }, new("g") };
        var path = RowMerge.PathTo(shown, row => row.RowKey == "a");
        Assert.Equal(["f", "a"], path.Select(row => row.RowKey));

        Assert.Equal(["f"], RowMerge.Neighbor(shown, Rows("f", "g"), path).Select(row => row.RowKey));
        Assert.Equal(["g"], RowMerge.Neighbor(shown, Rows("g"), path).Select(row => row.RowKey));
    }

    [Fact]
    public void TheFocusOfAFolderThatGoesTakesTheNextFolderNotTheRowInIt()
    {
        var shown = new ObservableCollection<Row> { new("above"), new("goes"), new("next") { Children = { new("in it") } } };
        var next = new[] { new Row("above"), new Row("next") { Children = { new("in it") } } };

        var stays = RowMerge.Neighbor(shown, next, RowMerge.PathTo(shown, row => row.RowKey == "goes"));

        Assert.Equal(["next"], stays.Select(row => row.RowKey));
    }

    private static ObservableCollection<Row> Rows(params string[] keys) => [.. keys.Select(key => new Row(key))];

    private sealed class Row(string key, string text = "") : IMergedRow<Row>
    {
        public string RowKey { get; } = key;

        public string Text { get; private set; } = text;

        public ObservableCollection<Row> Children { get; } = [];

        public void Take(Row newer) => Text = newer.Text;
    }
}
