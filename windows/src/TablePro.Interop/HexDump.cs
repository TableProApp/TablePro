namespace TablePro.Interop;

// Thin pass-through to the shared Rust core's xxd-style hex dump formatter.
public static class HexDump
{
    public static (string Text, long LeftOut) Format(ReadOnlySpan<byte> bytes, int editBudget)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(editBudget);
        var info = Native.CoreMethods.HexDump(bytes.ToArray(), (ulong)editBudget);
        return (info.Text, (long)info.LeftOut);
    }
}
