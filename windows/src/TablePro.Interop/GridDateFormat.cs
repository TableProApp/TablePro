namespace TablePro.Interop;

// How a grid lays out a date, a timestamp or a clock; the core writes each layout (core ADR 0128).
public enum GridDateFormat
{
    Iso,
    IsoDate,
    UsLong,
    UsShort,
    EuLong,
    EuShort,
}

internal static partial class Mapping
{
    public static Native.GridDateFormat DateFormat(GridDateFormat format) => format switch
    {
        GridDateFormat.Iso => Native.GridDateFormat.Iso,
        GridDateFormat.IsoDate => Native.GridDateFormat.IsoDate,
        GridDateFormat.UsLong => Native.GridDateFormat.UsLong,
        GridDateFormat.UsShort => Native.GridDateFormat.UsShort,
        GridDateFormat.EuLong => Native.GridDateFormat.EuLong,
        GridDateFormat.EuShort => Native.GridDateFormat.EuShort,
        _ => throw new ArgumentOutOfRangeException(nameof(format)),
    };
}
