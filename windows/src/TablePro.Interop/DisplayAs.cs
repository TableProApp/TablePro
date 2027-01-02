using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum TimestampUnit
{
    Seconds,
    Milliseconds,
    Microseconds,
    Nanoseconds,
}

public sealed record DisplayAsEntry(string Label, string Value);

// Display As formatters backed by tablepro_core::display_as.
public static class DisplayAs
{
    public static IReadOnlyList<DisplayAsEntry> UuidFromText(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return [.. Native.CoreMethods.DisplayAsUuidText(text).Select(entry => new DisplayAsEntry(entry.Label, entry.Value))];
    }

    public static IReadOnlyList<DisplayAsEntry> UuidFromBytes(ReadOnlySpan<byte> bytes, bool swappedTime = false)
    {
        if (bytes.Length != 16)
        {
            return [];
        }

        return
        [
            .. Native.CoreMethods.DisplayAsUuidBytes(bytes.ToArray(), swappedTime)
                .Select(entry => new DisplayAsEntry(entry.Label, entry.Value)),
        ];
    }

    public static TimestampUnit? DetectTimestampUnit(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return Native.CoreMethods.DisplayAsDetectTimestampUnit(text) switch
        {
            Native.TimestampUnitTag.Seconds => TimestampUnit.Seconds,
            Native.TimestampUnitTag.Milliseconds => TimestampUnit.Milliseconds,
            Native.TimestampUnitTag.Microseconds => TimestampUnit.Microseconds,
            Native.TimestampUnitTag.Nanoseconds => TimestampUnit.Nanoseconds,
            _ => null,
        };
    }

    public static string? FormatUnixTimestamp(string text, TimestampUnit unit)
    {
        ArgumentNullException.ThrowIfNull(text);
        var tag = unit switch
        {
            TimestampUnit.Seconds => Native.TimestampUnitTag.Seconds,
            TimestampUnit.Milliseconds => Native.TimestampUnitTag.Milliseconds,
            TimestampUnit.Microseconds => Native.TimestampUnitTag.Microseconds,
            TimestampUnit.Nanoseconds => Native.TimestampUnitTag.Nanoseconds,
            _ => throw new ArgumentOutOfRangeException(nameof(unit), unit, "Unknown timestamp unit."),
        };
        return Native.CoreMethods.DisplayAsUnixTimestamp(text, tag);
    }

    public static string? ExtractEmbeddedJson(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return Native.CoreMethods.DisplayAsEmbeddedJson(text);
    }
}
