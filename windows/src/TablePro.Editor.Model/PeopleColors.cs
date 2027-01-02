namespace TablePro.Editor.Model;

// The core gives each person a number from 0 to 7, the same on every device. No red, yellow or green: they mean error,
// warning and success. The Mac app has the same sixteen (LivePeopleColors.swift).
public static class PeopleColors
{
    public const int Count = 8;

    // Black and white have the same contrast with a surface this bright.
    private const double Middle = 0.179;

    public static IReadOnlyList<uint> OnLight { get; } =
        [0xFF0A5CCC, 0xFFB02187, 0xFF006E78, 0xFF8C5424, 0xFF753DBF, 0xFF4D5C6E, 0xFF4045AB, 0xFF993366];

    public static IReadOnlyList<uint> OnDark { get; } =
        [0xFF73B5FF, 0xFFFF8FD6, 0xFF5CD6DB, 0xFFE3B07D, 0xFFC9A1FF, 0xFFBAC7D6, 0xFFA8B0FF, 0xFFF2ABC9];

    public static IReadOnlyList<uint> On(uint background) => Luminance(background) > Middle ? OnLight : OnDark;

    public static double Contrast(uint one, uint other)
    {
        var (a, b) = (Luminance(one), Luminance(other));
        return (Math.Max(a, b) + 0.05) / (Math.Min(a, b) + 0.05);
    }

    private static double Luminance(uint color) =>
        0.2126 * Linear(color >> 16) + 0.7152 * Linear(color >> 8) + 0.0722 * Linear(color);

    private static double Linear(uint channel)
    {
        var value = (channel & 0xFF) / 255.0;
        return value <= 0.04045 ? value / 12.92 : Math.Pow((value + 0.055) / 1.055, 2.4);
    }
}
