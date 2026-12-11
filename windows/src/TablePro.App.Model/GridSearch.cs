using TablePro.Interop;

namespace TablePro.App.Model;

// The matches of one search, as the core keeps them.
public interface IGridMatches
{
    long Count { get; }

    bool IsCut { get; }

    FoundCell? At(long index);

    long? FirstFrom(long row);

    long? IndexOf(long row, int column);
}

public sealed class CoreMatches(GridFind find) : IGridMatches
{
    public long Count => find.Count;

    public bool IsCut => find.IsCut;

    public FoundCell? At(long index) => find.Get(index);

    public long? FirstFrom(long row) => find.FirstFrom(row);

    public long? IndexOf(long row, int column) => find.IndexOf(row, column);
}

// What the find bar says: nothing before a search answers, then the match it is on (0 when none) of the count.
public readonly record struct GridSearchStatus(bool Answered, long Position, long Count, bool AtLeast);

// The grid's find bar, as Linux's: a typed search goes to the first match from the cursor's row down, a search again
// over changed rows stays on the match it was on, and Next and Previous wrap.
public sealed class GridSearch
{
    private IGridMatches? _matches;
    private long? _current;

    // Where the search counts from: the focused cell when the bar opened, then each match it moved to.
    public FoundCell? Cursor { get; private set; }

    public long? Current => _current;

    public IGridMatches? Matches => _matches;

    public GridSearchStatus Status => _matches is null
        ? default
        : new GridSearchStatus(true, _current is { } index ? index + 1 : 0, _matches.Count, _matches.IsCut);

    public FoundCell? CurrentCell => _current is { } index ? _matches?.At(index) : null;

    public void Start(FoundCell? cursor)
    {
        Cursor = cursor;
        _matches = null;
        _current = null;
    }

    // An empty query answers nothing.
    public void Clear()
    {
        _matches = null;
        _current = null;
    }

    // Returns the match to show when a typed search moves to one.
    public FoundCell? Take(IGridMatches matches, bool moving)
    {
        ArgumentNullException.ThrowIfNull(matches);
        _matches = matches;
        _current = moving
            ? matches.FirstFrom(Cursor?.Row ?? 0)
            : Cursor is { } cursor ? matches.IndexOf(cursor.Row, cursor.Column) : null;
        if (moving && CurrentCell is { } found)
        {
            Cursor = found;
            return found;
        }
        return null;
    }

    // Off every match, the next is the first from the cursor's row down and the previous the one before it.
    public FoundCell? Step(bool forward)
    {
        if (_matches is not { Count: > 0 } matches)
        {
            return null;
        }
        var count = matches.Count;
        var from = _current ?? (matches.FirstFrom(Cursor?.Row ?? 0) is { } first
            ? (forward ? (first + count - 1) % count : first)
            : 0);
        _current = forward ? (from + 1) % count : (from + count - 1) % count;
        var found = matches.At(_current.Value);
        Cursor = found ?? Cursor;
        return found;
    }
}
