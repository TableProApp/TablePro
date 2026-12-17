using System.Globalization;
using System.Text;
using TablePro.Interop;

namespace TablePro.App.Model;

// The colors a diagram draws with, as ARGB. Every fill is opaque, so a line that runs under a card is hidden.
public sealed record DiagramColors(
    uint Background,
    uint Card,
    uint Header,
    uint Border,
    uint Text,
    uint DimText,
    uint Line,
    uint Accent,
    uint Highlight)
{
    // From the theme the window uses: its background, a card's text, its border and the accent, each as the theme
    // gives it; a translucent one is painted over what it sits on.
    public static DiagramColors FromTheme(uint windowBackground, uint card, uint text, uint dimText, uint border, uint accent)
    {
        var background = Opaque(windowBackground);
        var cardFill = Over(card, background);
        return new DiagramColors(
            background,
            cardFill,
            Over(WithAlpha(text, 0.06), cardFill),
            border,
            text,
            dimText,
            dimText,
            accent,
            Over(WithAlpha(accent, 0.16), cardFill));
    }

    // Top painted over an opaque bottom.
    public static uint Over(uint top, uint bottom)
    {
        var alpha = (top >> 24) / 255.0;
        uint Mix(int shift) =>
            (uint)Math.Round((((top >> shift) & 0xFF) * alpha) + (((bottom >> shift) & 0xFF) * (1 - alpha)));
        return 0xFF000000 | (Mix(16) << 16) | (Mix(8) << 8) | Mix(0);
    }

    public static uint WithAlpha(uint color, double alpha) =>
        ((uint)Math.Round(Math.Clamp(alpha, 0, 1) * ((color >> 24) & 0xFF)) << 24) | (color & 0x00FFFFFF);

    private static uint Opaque(uint color) => 0xFF000000 | (color & 0x00FFFFFF);
}

// A key's marks in crow's foot notation. At the referenced table one bar, then a second bar, or a circle when the key
// takes NULL; at the table that holds the key a fork for many or a bar for at most one, and a circle.
public sealed record DiagramMarks(IReadOnlyList<(DiagramPoint From, DiagramPoint To)> Lines, IReadOnlyList<DiagramPoint> Circles)
{
    public const double CircleRadius = 3.5;
    public const double LineWidth = 1.5;
    public const double SelectedLineWidth = 2.5;
    private const double BarHalf = 6;

    public static DiagramMarks Of(DiagramEdge edge, bool optional, bool unique)
    {
        List<(DiagramPoint, DiagramPoint)> lines = [];
        List<DiagramPoint> circles = [];
        void Bar(DiagramPoint at, double direction, double distance)
        {
            var x = at.X + (direction * distance);
            lines.Add((new DiagramPoint(x, at.Y - BarHalf), new DiagramPoint(x, at.Y + BarHalf)));
        }

        Bar(edge.End, edge.EndDirection, 6);
        if (optional)
        {
            circles.Add(new DiagramPoint(edge.End.X + (edge.EndDirection * 13), edge.End.Y));
        }
        else
        {
            Bar(edge.End, edge.EndDirection, 11);
        }

        if (unique)
        {
            Bar(edge.Start, edge.StartDirection, 6);
        }
        else
        {
            foreach (var spread in new[] { -BarHalf, 0, BarHalf })
            {
                lines.Add((
                    new DiagramPoint(edge.Start.X + (edge.StartDirection * 10), edge.Start.Y),
                    new DiagramPoint(edge.Start.X, edge.Start.Y + spread)));
            }
        }

        circles.Add(new DiagramPoint(edge.Start.X + (edge.StartDirection * 14), edge.Start.Y));
        return new DiagramMarks(lines, circles);
    }
}

// One row of a card as drawn: the badge, name and type already cut to their widths, an empty badge for no key.
public sealed record DiagramRowPicture(string Badge, string Name, string TypeName);

public sealed record DiagramCardPicture(
    DiagramCard Card,
    string Header,
    double NameX,
    IReadOnlyList<DiagramRowPicture> Rows,
    IReadOnlyList<int> HighlightedRows,
    bool Selected);

public sealed record DiagramEdgePicture(DiagramEdge Edge, DiagramMarks Marks, bool Selected);

// The fonts the app draws with, which an SVG names so a viewer picks the same.
public sealed record DiagramFonts(string Family, double Size, double BadgeSize, int HeaderWeight, int BadgeWeight);

// The whole diagram as an export draws it: Bounds is the part drawn, in diagram units, and at 100% one unit is a pixel.
// PadX is the room left of a header and a badge and right of a type.
public sealed record DiagramPicture(
    DiagramRect Bounds,
    IReadOnlyList<DiagramEdgePicture> Edges,
    IReadOnlyList<DiagramCardPicture> Cards,
    DiagramColors Colors,
    DiagramFonts Fonts,
    double PadX,
    string Title);

// An SVG of a picture, every coordinate in diagram units, so it scales without losing anything.
public static class DiagramSvg
{
    public const double CornerRadius = 8;

    public static string Write(DiagramPicture picture)
    {
        ArgumentNullException.ThrowIfNull(picture);
        var bounds = picture.Bounds;
        var colors = picture.Colors;
        var svg = new StringBuilder();
        svg.Append(CultureInfo.InvariantCulture, $"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{N(bounds.Width)}\" height=\"{N(bounds.Height)}\" viewBox=\"{N(bounds.X)} {N(bounds.Y)} {N(bounds.Width)} {N(bounds.Height)}\" font-family=\"{Escape(picture.Fonts.Family)}\" font-size=\"{N(picture.Fonts.Size)}\">\n");
        svg.Append(CultureInfo.InvariantCulture, $"<title>{Escape(picture.Title)}</title>\n");
        svg.Append(CultureInfo.InvariantCulture, $"<rect x=\"{N(bounds.X)}\" y=\"{N(bounds.Y)}\" width=\"{N(bounds.Width)}\" height=\"{N(bounds.Height)}\"{Paint("fill", colors.Background)}/>\n");
        foreach (var edge in picture.Edges.Where(edge => !edge.Selected).Concat(picture.Edges.Where(edge => edge.Selected)))
        {
            Edge(svg, edge, colors);
        }

        foreach (var card in picture.Cards)
        {
            Card(svg, card, picture);
        }

        svg.Append("</svg>\n");
        return svg.ToString();
    }

    private static void Edge(StringBuilder svg, DiagramEdgePicture picture, DiagramColors colors)
    {
        var edge = picture.Edge;
        var color = picture.Selected ? colors.Accent : colors.Line;
        var width = picture.Selected ? DiagramMarks.SelectedLineWidth : DiagramMarks.LineWidth;
        svg.Append(CultureInfo.InvariantCulture, $"<path d=\"M{P(edge.Start)} L{P(edge.StartStub)} C{P(edge.ControlStart)} {P(edge.ControlEnd)} {P(edge.EndStub)} L{P(edge.End)}\" fill=\"none\"{Paint("stroke", color)} stroke-width=\"{N(width)}\" stroke-linecap=\"round\"/>\n");
        if (picture.Marks.Lines.Count > 0)
        {
            var marks = string.Join(" ", picture.Marks.Lines.Select(line => $"M{P(line.From)} L{P(line.To)}"));
            svg.Append(CultureInfo.InvariantCulture, $"<path d=\"{marks}\" fill=\"none\"{Paint("stroke", color)} stroke-width=\"{N(DiagramMarks.LineWidth)}\" stroke-linecap=\"round\"/>\n");
        }

        foreach (var circle in picture.Marks.Circles)
        {
            svg.Append(CultureInfo.InvariantCulture, $"<circle cx=\"{N(circle.X)}\" cy=\"{N(circle.Y)}\" r=\"{N(DiagramMarks.CircleRadius)}\"{Paint("fill", colors.Card)}{Paint("stroke", color)} stroke-width=\"{N(DiagramMarks.LineWidth)}\"/>\n");
        }
    }

    private static void Card(StringBuilder svg, DiagramCardPicture picture, DiagramPicture whole)
    {
        var (colors, fonts, padX) = (whole.Colors, whole.Fonts, whole.PadX);
        var card = picture.Card;
        var bounds = card.Bounds;
        var header = new DiagramRect(bounds.X, bounds.Y, bounds.Width, card.Shape.HeaderHeight);
        svg.Append("<g>\n");
        svg.Append(CultureInfo.InvariantCulture, $"<rect x=\"{N(bounds.X)}\" y=\"{N(bounds.Y)}\" width=\"{N(bounds.Width)}\" height=\"{N(bounds.Height)}\" rx=\"{N(CornerRadius)}\"{Paint("fill", colors.Card)}/>\n");
        svg.Append(CultureInfo.InvariantCulture, $"<path d=\"{TopRounded(header)}\"{Paint("fill", picture.Selected ? colors.Highlight : colors.Header)}/>\n");
        foreach (var row in picture.HighlightedRows.Where(row => row >= 0 && row < card.Shape.Rows))
        {
            var rect = card.RowBounds(row);
            svg.Append(CultureInfo.InvariantCulture, $"<rect x=\"{N(rect.X)}\" y=\"{N(rect.Y)}\" width=\"{N(rect.Width)}\" height=\"{N(rect.Height)}\"{Paint("fill", colors.Highlight)}/>\n");
        }

        svg.Append(CultureInfo.InvariantCulture, $"<rect x=\"{N(header.X)}\" y=\"{N(header.Bottom - 1)}\" width=\"{N(header.Width)}\" height=\"1\"{Paint("fill", colors.Border)}/>\n");
        var outline = picture.Selected ? colors.Accent : colors.Border;
        var outlineWidth = picture.Selected ? 2 : 1;
        svg.Append(CultureInfo.InvariantCulture, $"<rect x=\"{N(bounds.X + (outlineWidth / 2.0))}\" y=\"{N(bounds.Y + (outlineWidth / 2.0))}\" width=\"{N(bounds.Width - outlineWidth)}\" height=\"{N(bounds.Height - outlineWidth)}\" rx=\"{N(CornerRadius)}\" fill=\"none\"{Paint("stroke", outline)} stroke-width=\"{N(outlineWidth)}\"/>\n");
        Text(svg, picture.Header, bounds.X + padX, header.Y + (header.Height / 2), colors.Text, fonts.HeaderWeight, null, false);
        for (var at = 0; at < picture.Rows.Count && at < card.Shape.Rows; at++)
        {
            var row = picture.Rows[at];
            var rect = card.RowBounds(at);
            var middle = rect.Y + (rect.Height / 2);
            if (row.Badge.Length > 0)
            {
                Text(svg, row.Badge, rect.X + padX, middle, colors.DimText, fonts.BadgeWeight, fonts.BadgeSize, false);
            }

            Text(svg, row.Name, rect.X + picture.NameX, middle, colors.Text, 400, null, false);
            Text(svg, row.TypeName, rect.Right - padX, middle, colors.DimText, 400, null, true);
        }

        svg.Append("</g>\n");
    }

    private static void Text(StringBuilder svg, string text, double x, double y, uint color, int weight, double? size, bool end)
    {
        if (text.Length == 0)
        {
            return;
        }

        svg.Append(CultureInfo.InvariantCulture, $"<text x=\"{N(x)}\" y=\"{N(y)}\" dominant-baseline=\"central\"");
        if (end)
        {
            svg.Append(" text-anchor=\"end\"");
        }

        if (weight != 400)
        {
            svg.Append(CultureInfo.InvariantCulture, $" font-weight=\"{weight}\"");
        }

        if (size is { } fontSize)
        {
            svg.Append(CultureInfo.InvariantCulture, $" font-size=\"{N(fontSize)}\"");
        }

        svg.Append(CultureInfo.InvariantCulture, $"{Paint("fill", color)}>{Escape(text)}</text>\n");
    }

    // The header's top corners follow the card's, its bottom stays square where the rows start.
    private static string TopRounded(DiagramRect rect)
    {
        var radius = Math.Min(CornerRadius, Math.Min(rect.Width, rect.Height) / 2);
        return string.Create(
            CultureInfo.InvariantCulture,
            $"M{N(rect.X)} {N(rect.Bottom)} L{N(rect.X)} {N(rect.Y + radius)} Q{N(rect.X)} {N(rect.Y)} {N(rect.X + radius)} {N(rect.Y)} L{N(rect.Right - radius)} {N(rect.Y)} Q{N(rect.Right)} {N(rect.Y)} {N(rect.Right)} {N(rect.Y + radius)} L{N(rect.Right)} {N(rect.Bottom)} Z");
    }

    // An SVG color takes no alpha, so a translucent one carries its opacity apart.
    private static string Paint(string attribute, uint color)
    {
        var rgb = string.Create(CultureInfo.InvariantCulture, $"#{color & 0x00FFFFFF:x6}");
        var alpha = (color >> 24) & 0xFF;
        return alpha == 0xFF
            ? $" {attribute}=\"{rgb}\""
            : string.Create(CultureInfo.InvariantCulture, $" {attribute}=\"{rgb}\" {attribute}-opacity=\"{N(alpha / 255.0)}\"");
    }

    private static string P(DiagramPoint point) => string.Create(CultureInfo.InvariantCulture, $"{N(point.X)} {N(point.Y)}");

    private static string N(double value) =>
        Math.Round(value, 2).ToString("0.##", CultureInfo.InvariantCulture);

    private static string Escape(string text)
    {
        var escaped = new StringBuilder(text.Length);
        foreach (var c in text)
        {
            switch (c)
            {
                case '&':
                    escaped.Append("&amp;");
                    break;
                case '<':
                    escaped.Append("&lt;");
                    break;
                case '>':
                    escaped.Append("&gt;");
                    break;
                case '"':
                    escaped.Append("&quot;");
                    break;
                case '\'':
                    escaped.Append("&apos;");
                    break;

                // XML 1.0 takes no control character but tab, line feed and carriage return.
                case < ' ' when c is not '\t' and not '\n' and not '\r':
                    escaped.Append('�');
                    break;
                default:
                    escaped.Append(c);
                    break;
            }
        }

        return escaped.ToString();
    }
}
