using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// What a paste reads: the cells a grid copy offered beside its text (GridCopy.CellsFormat), else the text.
public abstract record PasteSource
{
    private static long? _byteLimit;

    private PasteSource()
    {
    }

    // The most a paste reads, in UTF-8 bytes; a host stops reading another program's clipboard there.
    public static long ByteLimit => _byteLimit ??= Mapping.Count(Native.CoreMethods.PasteByteLimit());

    public sealed record Cells(string Json) : PasteSource;

    public sealed record Text(string Value) : PasteSource;
}

public abstract record PasteRead
{
    private PasteRead()
    {
    }

    // No rows in it.
    public sealed record Empty : PasteRead
    {
        public static Empty Instance { get; } = new();
    }

    // More than a paste reads at once.
    public sealed record TooLarge : PasteRead
    {
        public static TooLarge Instance { get; } = new();
    }

    // One value alone, for the cell the paste started at; null is a NULL.
    public sealed record Value(string? Text) : PasteRead;

    public sealed record Rows(IPastedRows Pasted) : PasteRead;

    // A line with more fields than any table has.
    public sealed record TooWide(long Line, long Limit) : PasteRead;

    public sealed record Unreadable : PasteRead
    {
        public static Unreadable Instance { get; } = new();
    }

    // A value its column cannot read; Reason is the cell edit's code.
    public sealed record Refused(CsvRowFault Fault) : PasteRead;
}

// Rows read against one editor's columns, held by the core until TableEditor.InsertPasted takes them.
public interface IPastedRows : IDisposable
{
    long Count { get; }

    // Values no column could take: past the last column, under a header no column has, or for one the server fills.
    long Skipped { get; }

    // Each row becomes a pending row, so a paste this large asks first.
    bool AsksFirst { get; }
}

internal sealed class PastedRows : IPastedRows
{
    internal PastedRows(Native.PastedRows rows)
    {
        Handle = rows;
        Count = Mapping.Count(rows.Count());
        Skipped = Mapping.Count(rows.Skipped());
        AsksFirst = rows.AsksFirst();
    }

    public long Count { get; }

    public long Skipped { get; }

    public bool AsksFirst { get; }

    public Native.PastedRows Handle { get; }

    public void Dispose() => Handle.Dispose();
}

internal static partial class Mapping
{
    public static PasteRead PasteRead(Native.PasteRead read) => read switch
    {
        Native.PasteRead.Nothing => Interop.PasteRead.Empty.Instance,
        Native.PasteRead.TooLarge => Interop.PasteRead.TooLarge.Instance,
        Native.PasteRead.Value value => new Interop.PasteRead.Value(value.Text),
        Native.PasteRead.Rows rows => new Interop.PasteRead.Rows(new PastedRows(rows.RowsValue)),
        Native.PasteRead.TooWide wide => new Interop.PasteRead.TooWide(Count(wide.Line), Count(wide.Limit)),
        Native.PasteRead.Refused refused => new Interop.PasteRead.Refused(new CsvRowFault(
            Count(refused.Fault.Line),
            refused.Fault.Column,
            refused.Fault.Text,
            refused.Fault.Reason)),
        _ => Interop.PasteRead.Unreadable.Instance,
    };
}
