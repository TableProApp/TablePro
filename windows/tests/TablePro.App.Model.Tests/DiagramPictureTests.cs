using System.Xml.Linq;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class DiagramPictureTests
{
    private static readonly XNamespace Svg = "http://www.w3.org/2000/svg";

    private static readonly DiagramEdge Leftward = new(
        new DiagramPoint(400, 92),
        new DiagramPoint(382, 92),
        new DiagramPoint(300, 92),
        new DiagramPoint(300, 144),
        new DiagramPoint(218, 144),
        new DiagramPoint(200, 144),
        -1,
        1);

    [Fact]
    public void ATranslucentCardIsMadeOpaqueOverTheWindow()
    {
        Assert.Equal(0xFF808080u, DiagramColors.Over(0x80FFFFFF, 0xFF000000));

        var colors = DiagramColors.FromTheme(0xFF202020, 0x0DFFFFFF, 0xFFFFFFFF, 0xC5FFFFFF, 0x19000000, 0xFF60CDFF);

        foreach (var fill in new[] { colors.Background, colors.Card, colors.Header, colors.Highlight })
        {
            Assert.Equal(0xFFu, fill >> 24);
        }

        Assert.True((colors.Card & 0xFF) > (colors.Background & 0xFF), "a card stands out from the window");
        Assert.Equal(0xFFFFFFFFu, colors.Text);
        Assert.Equal(colors.DimText, colors.Line);
    }

    [Fact]
    public void ManyRowsPointingAtOneTakeAForkAndANullableKeyACircle()
    {
        var marks = DiagramMarks.Of(Leftward, optional: true, unique: false);

        // At the referenced table: one bar and the circle of zero or one.
        Assert.Contains((new DiagramPoint(206, 138), new DiagramPoint(206, 150)), marks.Lines);
        Assert.Contains(new DiagramPoint(213, 144), marks.Circles);
        // At the holder: a fork of three lines from 10 units out, and its own circle.
        Assert.Equal(3, marks.Lines.Count(line => line.From == new DiagramPoint(390, 92)));
        Assert.Contains(new DiagramPoint(386, 92), marks.Circles);
        Assert.Equal(4, marks.Lines.Count);
    }

    [Fact]
    public void AOneToOneKeyTakesBarsAtBothEnds()
    {
        var marks = DiagramMarks.Of(Leftward, optional: false, unique: true);

        Assert.Contains((new DiagramPoint(211, 138), new DiagramPoint(211, 150)), marks.Lines);
        Assert.Contains((new DiagramPoint(394, 86), new DiagramPoint(394, 98)), marks.Lines);
        Assert.Equal(3, marks.Lines.Count);
        Assert.Single(marks.Circles);
    }

    [Fact]
    public void AnSvgDrawsEveryCardAndLineWithItsTextEscaped()
    {
        var picture = Picture(selected: false);

        var text = DiagramSvg.Write(picture);
        var svg = XDocument.Parse(text).Root!;

        Assert.Equal(Svg + "svg", svg.Name);
        Assert.Equal("-40 -40 680 320", svg.Attribute("viewBox")!.Value);
        Assert.Equal("Tables in sales & more", svg.Element(Svg + "title")!.Value);
        var texts = svg.Descendants(Svg + "text").Select(element => element.Value).ToList();
        Assert.Equal<string>(["orders", "PK", "id", "integer", "customer_<id>", "text", "customers"], texts);
        Assert.Equal("end", svg.Descendants(Svg + "text").Single(element => element.Value == "integer").Attribute("text-anchor")!.Value);
        Assert.Equal(2, svg.Descendants(Svg + "circle").Count());
        Assert.StartsWith("M400 92 L382 92 C300 92 300 144 218 144 L200 144", svg.Descendants(Svg + "path").First().Attribute("d")!.Value, StringComparison.Ordinal);
    }

    [Fact]
    public void ASelectedTableDrawsInTheAccentWithItsKeyRowsMarked()
    {
        var picture = Picture(selected: true);

        var svg = XDocument.Parse(DiagramSvg.Write(picture)).Root!;

        Assert.Contains(
            svg.Descendants(Svg + "path"),
            path => path.Attribute("stroke")?.Value == "#60cdff" && path.Attribute("stroke-width")?.Value == "2.5");
        Assert.Contains(
            svg.Descendants(Svg + "rect"),
            rect => rect.Attribute("y")?.Value == "56" && rect.Attribute("fill")?.Value == "#203a46");
    }

    [Fact]
    public void AControlCharacterInANameStillMakesAnSvg()
    {
        var picture = Picture(selected: false) with { Title = "bad\u0001name" };

        var svg = XDocument.Parse(DiagramSvg.Write(picture)).Root!;

        Assert.Equal("bad�name", svg.Element(Svg + "title")!.Value);
    }

    private static DiagramPicture Picture(bool selected)
    {
        var shape = new DiagramCardShape(200, 32, 24, 2, 4);
        var orders = new DiagramCardPicture(
            new DiagramCard(new DiagramPoint(400, 0), shape),
            "orders",
            40,
            [new DiagramRowPicture("PK", "id", "integer"), new DiagramRowPicture(string.Empty, "customer_<id>", "text")],
            selected ? [1] : [],
            selected);
        var customers = new DiagramCardPicture(
            new DiagramCard(new DiagramPoint(0, 100), shape with { Rows = 0 }),
            "customers",
            12,
            [],
            [],
            false);
        var colors = new DiagramColors(
            0xFF202020, 0xFF2C2C2C, 0xFF333333, 0x19FFFFFF, 0xFFFFFFFF, 0xC5FFFFFF, 0xC5FFFFFF, 0xFF60CDFF, 0xFF203A46);
        return new DiagramPicture(
            new DiagramRect(-40, -40, 680, 320),
            [new DiagramEdgePicture(Leftward, DiagramMarks.Of(Leftward, optional: true, unique: false), selected)],
            [orders, customers],
            colors,
            new DiagramFonts("Segoe UI Variable Text, Segoe UI, sans-serif", 14, 10.5, 600, 700),
            12,
            "Tables in sales & more");
    }
}
