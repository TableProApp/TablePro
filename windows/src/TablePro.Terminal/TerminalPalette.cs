using Microsoft.UI.Xaml;
using TablePro.Editor.Model;
using TablePro.Graphics;
using TablePro.Interop;
using TablePro.Terminal.Model;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace TablePro.Terminal;

// The terminal in the colors the SQL editor beside it draws with: the scheme picked for the appearance, else the
// Windows theme's, and the system's colors in high contrast. The 16 ANSI colors stay the library's on a dark
// background and turn darker on a light one.
internal sealed record TerminalPalette(
    Color Background,
    Color Text,
    Color? Cursor,
    Color Selection,
    Color? SelectionText,
    Color SearchMatch,
    Color SearchCurrent,
    bool HighContrast)
{
    public static TerminalPalette Resolve(ElementTheme theme, ColorScheme? scheme)
    {
        if (new AccessibilitySettings().HighContrast)
        {
            var window = ThemeColors.System("SystemColorWindowColor", ThemeColors.FromArgb(0xFF000000u));
            var text = ThemeColors.System("SystemColorWindowTextColor", ThemeColors.FromArgb(0xFFFFFFFFu));
            return new TerminalPalette(
                window,
                text,
                text,
                ThemeColors.System("SystemColorHighlightColor", ThemeColors.FromArgb(0xFF1AEBFFu)),
                ThemeColors.System("SystemColorHighlightTextColor", ThemeColors.FromArgb(0xFF000000u)),
                // The current match as the selection is, the others in the hot-light color, each with the highlight's
                // text color over it.
                ThemeColors.System("SystemColorHotlightColor", ThemeColors.FromArgb(0xFFFFFF00u)),
                ThemeColors.System("SystemColorHighlightColor", ThemeColors.FromArgb(0xFF1AEBFFu)),
                HighContrast: true);
        }

        var dark = scheme?.IsDark ?? theme == ElementTheme.Dark;
        var accent = ThemeColors.Theme("SystemAccentColor", theme, ThemeColors.FromArgb(0xFF0078D4u));
        if (scheme is not null)
        {
            return new TerminalPalette(
                ThemeColors.FromArgb(scheme.Background),
                ThemeColors.FromArgb(scheme.Text),
                ThemeColors.FromArgb(scheme.Cursor),
                ThemeColors.FromArgb(scheme.Selection),
                null,
                ThemeColors.FromArgb(dark ? 0x80A27A00u : 0x80FFD54Fu),
                ThemeColors.FromArgb(dark ? 0xC0D19A00u : 0xC0FFB300u),
                HighContrast: false);
        }

        return new TerminalPalette(
            dark
                ? ThemeColors.Theme("SolidBackgroundFillColorSecondary", theme, ThemeColors.FromArgb(0xFF1C1C1Cu))
                : ThemeColors.Theme("SolidBackgroundFillColorQuarternary", theme, ThemeColors.FromArgb(0xFFFFFFFFu)),
            Opaque(ThemeColors.Theme("TextFillColorPrimary", theme, ThemeColors.FromArgb(dark ? 0xFFFFFFFFu : 0xE4000000u)), dark),
            null,
            Color.FromArgb(dark ? (byte)0x70 : (byte)0x55, accent.R, accent.G, accent.B),
            null,
            ThemeColors.FromArgb(dark ? 0x80A27A00u : 0x80FFD54Fu),
            ThemeColors.FromArgb(dark ? 0xC0D19A00u : 0xC0FFB300u),
            HighContrast: false);
    }

    public TerminalTheme Theme
    {
        get
        {
            var background = Rgb(Background);
            IReadOnlyList<Rgb> ansi = HighContrast ? [] : TerminalColors.AnsiFor(new Rgb(background.Red, background.Green, background.Blue));
            return new TerminalTheme(
                Rgb(Text),
                background,
                Cursor is { } cursor ? Rgb(cursor) : null,
                [.. ansi.Select(color => new TerminalColor(color.Red, color.Green, color.Blue))]);
        }
    }

    // The library takes opaque colors, so a translucent theme text is laid over the background it sits on.
    private static Color Opaque(Color color, bool dark)
    {
        if (color.A == 0xFF)
        {
            return color;
        }

        var under = dark ? (byte)0x1C : (byte)0xFF;
        byte Mix(byte channel) => (byte)((channel * color.A + under * (255 - color.A)) / 255);
        return Color.FromArgb(0xFF, Mix(color.R), Mix(color.G), Mix(color.B));
    }

    private static TerminalColor Rgb(Color color) => new(color.R, color.G, color.B);
}
