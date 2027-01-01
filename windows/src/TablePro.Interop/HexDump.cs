namespace TablePro.Interop;

// Bytes as the core lays them out: an offset, 16 bytes in hex and their printable text on each line.
public static class HexDump
{
    public static string Format(ReadOnlySpan<byte> bytes) => Native.CoreMethods.HexDump(bytes.ToArray());
}
