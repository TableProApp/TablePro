namespace TablePro.Terminal.Model;

public readonly record struct Rgb(byte Red, byte Green, byte Blue)
{
    // 0xRRGGBBAA, as a frame carries colors.
    public static Rgb FromPacked(uint rgba) => new((byte)(rgba >> 24), (byte)(rgba >> 16), (byte)(rgba >> 8));

    public static byte Alpha(uint rgba) => (byte)rgba;

    public bool IsDark => 0.2126 * Red + 0.7152 * Green + 0.0722 * Blue < 128;
}

// The 16 ANSI colors stay the library's own on a dark background; a light one gets darker variants, so yellow and
// white text stay readable, as the macOS view does.
public static class TerminalColors
{
    public static IReadOnlyList<Rgb> LightAnsi { get; } =
    [
        new(0x00, 0x00, 0x00), new(0xB2, 0x18, 0x18), new(0x18, 0x80, 0x18), new(0x8A, 0x6A, 0x00),
        new(0x18, 0x40, 0xB2), new(0x8A, 0x18, 0x8A), new(0x10, 0x7A, 0x8A), new(0x6E, 0x6E, 0x6E),
        new(0x55, 0x55, 0x55), new(0xD0, 0x30, 0x30), new(0x22, 0x9A, 0x22), new(0xA0, 0x7C, 0x00),
        new(0x30, 0x5C, 0xD0), new(0xA8, 0x30, 0xA8), new(0x18, 0x90, 0xA0), new(0x3A, 0x3A, 0x3A),
    ];

    public static IReadOnlyList<Rgb> AnsiFor(Rgb background) => background.IsDark ? [] : LightAnsi;
}
