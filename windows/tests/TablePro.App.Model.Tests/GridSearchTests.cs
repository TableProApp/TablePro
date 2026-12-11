using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The grid's find bar moves through the core's matches as Linux's does (linux find_bar.rs).
public sealed class GridSearchTests
{
    // "apple" is in row 0's fruit, row 1's note, and both of row 2's, with the note column shown first.
    private static readonly Matches Orchard = new([new(0, 1), new(1, 2), new(2, 2), new(2, 1)]);

    [Fact]
    public void ATypedSearchGoesToTheFirstMatchAtOrBelowTheCursorsRow()
    {
        var search = new GridSearch();
        search.Start(new FoundCell(1, 1));

        var shown = search.Take(Orchard, moving: true);

        Assert.Equal(new FoundCell(1, 2), shown);
        Assert.Equal(new GridSearchStatus(true, 2, 4, false), search.Status);
    }

    [Fact]
    public void NextAndPreviousWrap()
    {
        var search = new GridSearch();
        search.Start(null);
        search.Take(Orchard, moving: true);

        var visited = Enumerable.Range(0, 4).Select(_ => search.Step(forward: true)).ToList();

        Assert.Equal([new FoundCell(1, 2), new FoundCell(2, 2), new FoundCell(2, 1), new FoundCell(0, 1)], visited);
        Assert.Equal(new FoundCell(2, 1), search.Step(forward: false));
        Assert.Equal(new GridSearchStatus(true, 4, 4, false), search.Status);
    }

    [Fact]
    public void ASearchAgainStaysOnItsMatchOrOnNone()
    {
        var search = new GridSearch();
        search.Start(null);
        search.Take(Orchard, moving: true);
        search.Step(forward: true);

        Assert.Null(search.Take(new Matches([new(0, 0), new(1, 2)]), moving: false));
        Assert.Equal(new GridSearchStatus(true, 2, 2, false), search.Status);
        search.Take(new Matches([new(0, 0)]), moving: false);
        Assert.Equal(new GridSearchStatus(true, 0, 1, false), search.Status);
        Assert.Equal(new FoundCell(0, 0), search.Step(forward: true));
    }

    [Fact]
    public void OffEveryMatchNextIsTheFirstFromTheCursorAndPreviousTheOneBefore()
    {
        var forward = new GridSearch();
        forward.Start(new FoundCell(2, 0));
        forward.Take(Orchard, moving: false);
        var backward = new GridSearch();
        backward.Start(new FoundCell(2, 0));
        backward.Take(Orchard, moving: false);

        Assert.Equal(new FoundCell(2, 2), forward.Step(forward: true));
        Assert.Equal(new FoundCell(1, 2), backward.Step(forward: false));
    }

    [Fact]
    public void NoMatchSaysNoneAndACutSearchSaysAtLeast()
    {
        var search = new GridSearch();
        Assert.False(search.Status.Answered);
        search.Start(null);

        Assert.Null(search.Take(new Matches([]), moving: true));
        Assert.Equal(new GridSearchStatus(true, 0, 0, false), search.Status);
        Assert.Null(search.Step(forward: true));
        search.Take(new Matches([new(0, 0)], cut: true), moving: true);
        Assert.True(search.Status.AtLeast);
        search.Clear();
        Assert.False(search.Status.Answered);
    }

    private sealed class Matches(IReadOnlyList<FoundCell> cells, bool cut = false) : IGridMatches
    {
        public long Count => cells.Count;

        public bool IsCut => cut;

        public FoundCell? At(long index) => index >= 0 && index < cells.Count ? cells[(int)index] : null;

        public long? FirstFrom(long row)
        {
            if (cells.Count == 0)
            {
                return null;
            }
            var at = cells.ToList().FindIndex(cell => cell.Row >= row);
            return at < 0 ? 0 : at;
        }

        public long? IndexOf(long row, int column)
        {
            var at = cells.ToList().FindIndex(cell => cell.Row == row && cell.Column == column);
            return at < 0 ? null : at;
        }
    }
}
