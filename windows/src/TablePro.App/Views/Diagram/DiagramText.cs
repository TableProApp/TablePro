using System.Globalization;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.Foundation;
using Windows.UI.Text;

namespace TablePro.App.Views;

internal enum DiagramTextStyle
{
    Plain,
    Header,
    Badge,
}

// One row of a card's text as shown, its badge empty for a column that is no key.
internal sealed record DiagramRowLabel(string Badge, string Name, string TypeName);

// A card's text and the shape the core gave it from the text's measured size.
internal sealed record DiagramCardLabels(string Header, IReadOnlyList<DiagramRowLabel> Rows, DiagramCardLayout Layout);

// Text measured as the cards show it, by one TextBlock off screen, so the core sizes each card to its text.
internal sealed class DiagramText
{
    public const double FontSize = 14;

    private const string Ellipsis = "…";

    private readonly TextBlock _measure = new() { TextWrapping = TextWrapping.NoWrap, FontSize = FontSize };
    private readonly Dictionary<(string Text, DiagramTextStyle Style), DiagramTextSize> _sizes = [];
    private readonly DiagramTextMetrics _metrics = DiagramGeometry.TextMetrics;

    public static double BadgeSize => FontSize * DiagramGeometry.TextMetrics.BadgeScale;

    public static FontWeight Weight(DiagramTextStyle style) => style switch
    {
        DiagramTextStyle.Header => FontWeights.SemiBold,
        DiagramTextStyle.Badge => FontWeights.Bold,
        _ => FontWeights.Normal,
    };

    public static double FontSizeOf(DiagramTextStyle style) => style == DiagramTextStyle.Badge ? BadgeSize : FontSize;

    public DiagramTextMetrics Metrics => _metrics;

    public DiagramCardLabels LayOut(DiagramTable table)
    {
        ArgumentNullException.ThrowIfNull(table);
        var rows = table.Columns
            .Select(column => new DiagramRowLabel(Badge(column), column.Name, column.TypeName))
            .ToList();
        var header = Cut(table.Table.Name, DiagramTextStyle.Header, _metrics.MaxHeader);
        var measured = rows
            .Select(row => new DiagramRowText(
                row.Badge.Length > 0 ? Cut(row.Badge, DiagramTextStyle.Badge, _metrics.MaxName) : null,
                Cut(row.Name, DiagramTextStyle.Plain, _metrics.MaxName),
                Cut(row.TypeName, DiagramTextStyle.Plain, _metrics.MaxType)))
            .ToList();
        return new DiagramCardLabels(table.Table.Name, rows, DiagramGeometry.LayOutCard(header, measured));
    }

    public DiagramTextSize Measure(string text, DiagramTextStyle style)
    {
        if (_sizes.TryGetValue((text, style), out var known))
        {
            return known;
        }

        _measure.Text = text;
        _measure.FontWeight = Weight(style);
        _measure.FontSize = FontSizeOf(style);
        _measure.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        var size = new DiagramTextSize(Math.Ceiling(_measure.DesiredSize.Width), Math.Ceiling(_measure.DesiredSize.Height));
        _sizes[(text, style)] = size;
        return size;
    }

    // The text as a card shows it: whole, or cut at a character with an ellipsis where it is wider than max.
    public string Trimmed(string text, DiagramTextStyle style, double max)
    {
        if (Measure(text, style).Width <= max)
        {
            return text;
        }

        var starts = StringInfo.ParseCombiningCharacters(text);
        var (fits, over) = (0, starts.Length);
        while (over - fits > 1)
        {
            var middle = (fits + over) / 2;
            if (Measure(text[..starts[middle]] + Ellipsis, style).Width <= max)
            {
                fits = middle;
            }
            else
            {
                over = middle;
            }
        }

        return text[..starts[fits]] + Ellipsis;
    }

    private DiagramTextSize Cut(string text, DiagramTextStyle style, double max)
    {
        var size = Measure(text, style);
        return size with { Width = Math.Min(size.Width, max) };
    }

    private static string Badge(DiagramColumn column) => (column.PrimaryKey, column.ForeignKey) switch
    {
        (true, true) => Strings.Get("DiagramBadgePrimaryForeign"),
        (true, false) => Strings.Get("DiagramBadgePrimary"),
        (false, true) => Strings.Get("DiagramBadgeForeign"),
        _ => string.Empty,
    };
}
