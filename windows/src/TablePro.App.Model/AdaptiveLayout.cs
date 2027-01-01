namespace TablePro.App.Model;

// The command palette's place in its window, in effective pixels.
public readonly record struct PalettePlace(double Left, double Top, double Width, double MaxHeight);

// The widths, in effective pixels, at which a view's parts stop fitting side by side.
public static class AdaptiveLayout
{
    public const double DetailsWidth = 320;

    // The grid keeps more than half of the narrowest tab that shows both.
    private const double DetailsBesideFrom = 680;
    private const double FilterRuleOnOneLineFrom = 640;
    private const double FormStatusBesideFrom = 680;
    // The list is 280 wide, and a page's cards need about 400 with their margins.
    private const double SettingsListBesideFrom = 760;
    private const double TwoLineRuleHeight = 72;
    private const double PaletteWidth = 640;
    private const double PaletteHeight = 460;
    private const double PaletteMargin = 24;

    public static bool DetailsBeside(double tabWidth) => tabWidth >= DetailsBesideFrom;

    public static bool FilterRuleOnOneLine(double barWidth) => barWidth >= FilterRuleOnOneLineFrom;

    // Apply and Clear share the line of Match and Presets while each keeps the width it asks for.
    public static bool FilterCommandsBeside(double barWidth, double spacing, IReadOnlyList<double> wanted)
    {
        ArgumentNullException.ThrowIfNull(wanted);
        return wanted.Sum() + (spacing * Math.Max(0, wanted.Count - 1)) <= barWidth;
    }

    public static bool TitleBarNames(double windowWidth) => windowWidth >= WorkspaceLayout.MediumWidth;

    // A third of the tab, and never less than one rule on two lines.
    public static double FilterRulesHeight(double tabHeight) => Math.Max(TwoLineRuleHeight, tabHeight / 3);

    public static bool FormStatusBeside(double footerWidth) => footerWidth >= FormStatusBesideFrom;

    public static bool SettingsListBeside(double width) => width >= SettingsListBesideFrom;

    // Each part as wide as it asks while they all fit; past that, the widest ones share what the others leave.
    public static IReadOnlyList<double> ShareWidth(double available, IReadOnlyList<double> wanted)
    {
        ArgumentNullException.ThrowIfNull(wanted);
        var widths = new double[wanted.Count];
        var left = Math.Max(0, available);
        var waiting = wanted.Count;
        foreach (var part in Enumerable.Range(0, wanted.Count).OrderBy(part => wanted[part]))
        {
            widths[part] = Math.Min(wanted[part], left / waiting);
            left -= widths[part];
            waiting--;
        }

        return widths;
    }

    public static PalettePlace Palette(double windowWidth, double windowHeight)
    {
        var width = Math.Clamp(windowWidth - (2 * PaletteMargin), 0, PaletteWidth);
        var top = Math.Max(PaletteMargin, windowHeight * 0.18);
        return new PalettePlace(
            Math.Max(0, (windowWidth - width) / 2),
            top,
            width,
            Math.Clamp(windowHeight - top - PaletteMargin, 0, PaletteHeight));
    }
}
