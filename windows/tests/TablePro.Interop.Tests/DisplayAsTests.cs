using TablePro.Interop;

namespace TablePro.Interop.Tests;

public sealed class DisplayAsTests
{
    private static readonly byte[] SampleUuid =
    [
        0x55, 0x0e, 0x84, 0x00, 0xe2, 0x9b, 0x41, 0xd4, 0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00, 0x00,
    ];

    private static readonly byte[] SwappedSampleUuid =
    [
        0x41, 0xd4, 0xe2, 0x9b, 0x55, 0x0e, 0x84, 0x00, 0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00, 0x00,
    ];

    [Fact]
    public void UuidFormatsFromTextAndBytes()
    {
        var fromText = DisplayAs.UuidFromText("550e8400-e29b-41d4-a716-446655440000");
        var fromBytes = DisplayAs.UuidFromBytes(SampleUuid);
        var fromSwapped = DisplayAs.UuidFromBytes(SwappedSampleUuid, swappedTime: true);

        Assert.Equal(8, fromText.Count);
        Assert.Equal(fromText, fromBytes);
        Assert.Equal(fromText, fromSwapped);
        Assert.Equal("550e8400-e29b-41d4-a716-446655440000", fromText[0].Value);
        Assert.Equal("VQ6EAOKbQdSnFkRmVUQAAA==", fromText[^1].Value);
        Assert.Equal(fromText, DisplayAs.UuidFromText("550E8400E29B41D4A716446655440000"));
        Assert.Equal(fromText, DisplayAs.UuidFromText("{550e8400-e29b-41d4-a716-446655440000}"));
        Assert.Equal(fromText, DisplayAs.UuidFromText("urn:uuid:550e8400-e29b-41d4-a716-446655440000"));
        Assert.Empty(DisplayAs.UuidFromText("not-a-uuid"));
        Assert.Empty(DisplayAs.UuidFromBytes([1, 2, 3]));
    }

    [Fact]
    public void UnixTimestampsDetectAndFormat()
    {
        Assert.Equal(TimestampUnit.Seconds, DisplayAs.DetectTimestampUnit("1700000000"));
        Assert.Equal(TimestampUnit.Milliseconds, DisplayAs.DetectTimestampUnit("1700000000123"));
        Assert.Equal(TimestampUnit.Microseconds, DisplayAs.DetectTimestampUnit("1700000000123456"));
        Assert.Equal(TimestampUnit.Nanoseconds, DisplayAs.DetectTimestampUnit("1700000000123456789"));
        Assert.Null(DisplayAs.DetectTimestampUnit("42"));

        Assert.Equal("2023-11-14T22:13:20Z", DisplayAs.FormatUnixTimestamp("1700000000", TimestampUnit.Seconds));
        Assert.Equal("2023-11-14T22:13:20.123Z", DisplayAs.FormatUnixTimestamp("1700000000123", TimestampUnit.Milliseconds));
        Assert.Equal("2023-11-14T22:13:20.123456Z", DisplayAs.FormatUnixTimestamp("1700000000123456", TimestampUnit.Microseconds));
        Assert.Equal("2023-11-14T22:13:20.123456789Z", DisplayAs.FormatUnixTimestamp("1700000000123456789", TimestampUnit.Nanoseconds));
        Assert.Equal("1969-12-31T23:59:59.999Z", DisplayAs.FormatUnixTimestamp("-1", TimestampUnit.Milliseconds));
        Assert.Null(DisplayAs.FormatUnixTimestamp("9223372036854775807", TimestampUnit.Seconds));
        Assert.Null(DisplayAs.FormatUnixTimestamp("-9223372036854775808", TimestampUnit.Seconds));
    }

    [Fact]
    public void EmbeddedJsonExtractsFromLogsAndEscapedStrings()
    {
        Assert.Equal(
            "{\n  \"id\": 7,\n  \"user\": \"ada\"\n}",
            DisplayAs.ExtractEmbeddedJson("""2026-01-02 ERROR payload={"user":"ada","id":7} done"""));
        Assert.Equal(
            "{\n  \"ok\": true\n}",
            DisplayAs.ExtractEmbeddedJson("\"{\\\"ok\\\":true}\""));
        Assert.Equal("[\n  1,\n  2\n]", DisplayAs.ExtractEmbeddedJson("items=[1,2] ok"));
        Assert.Null(DisplayAs.ExtractEmbeddedJson("[WARN] " + new string('[', 70) + new string(']', 70)));
        Assert.Null(DisplayAs.ExtractEmbeddedJson("plain text"));
    }
}
