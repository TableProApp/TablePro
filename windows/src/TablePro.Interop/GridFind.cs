using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A cell by its row in the set as shown and its column in the set.
public readonly record struct FoundCell(long Row, int Column);

// The cells a find's text is in, row by row and along each row in the order the grid shows its columns.
public sealed class GridFind : IDisposable
{
    private readonly Native.GridFind _find;

    internal GridFind(Native.GridFind find)
    {
        _find = find;
        Count = checked((long)find.Count());
        IsCut = find.IsCut();
    }

    public long Count { get; }

    // The search stopped at its limit, so Count is a floor.
    public bool IsCut { get; }

    public FoundCell? Get(long index) =>
        index < 0 ? null : CoreCall.Run(() => _find.Get((ulong)index)) is { } found ? Cell(found) : null;

    // The first match in row or below it, else the first of all; null when nothing matched.
    public long? FirstFrom(long row) =>
        CoreCall.Run(() => _find.FirstFrom((ulong)Math.Max(0, row))) is { } index ? checked((long)index) : null;

    public long? IndexOf(long row, int column) =>
        row < 0 || column < 0
            ? null
            : CoreCall.Run(() => _find.IndexOf((ulong)row, (uint)column)) is { } index ? checked((long)index) : null;

    // The matches in count rows from first, for the rows a grid draws.
    public IReadOnlyList<FoundCell> InRows(long first, long count)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(first);
        ArgumentOutOfRangeException.ThrowIfNegative(count);
        return [.. CoreCall.Run(() => _find.InRows((ulong)first, (ulong)count)).Select(Cell)];
    }

    public void Dispose() => _find.Dispose();

    private static FoundCell Cell(Native.FoundCell found) => new(checked((long)found.Row), checked((int)found.Column));
}
