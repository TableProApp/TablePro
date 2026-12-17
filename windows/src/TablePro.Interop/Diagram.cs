using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// In diagram units, which are logical pixels at 100% (core/docs/decisions/0130-the-er-diagram-lives-in-the-core.md).
public readonly record struct DiagramPoint(double X, double Y);

public readonly record struct DiagramRect(double X, double Y, double Width, double Height)
{
    public double Right => X + Width;

    public double Bottom => Y + Height;
}

// Footer sits below the last row, so it does not touch the card's edge.
public readonly record struct DiagramCardShape(double Width, double HeaderHeight, double RowHeight, int Rows, double Footer)
{
    public double Height => HeaderHeight + (RowHeight * Rows) + Footer;
}

public readonly record struct DiagramCard(DiagramPoint At, DiagramCardShape Shape)
{
    public DiagramRect Bounds => new(At.X, At.Y, Shape.Width, Shape.Height);

    public DiagramRect RowBounds(int row) =>
        new(At.X, At.Y + Shape.HeaderHeight + (Shape.RowHeight * row), Shape.Width, Shape.RowHeight);
}

// Straight out of each card for its markers, then a cubic curve from StartStub through the two controls to EndStub.
// Start is at the card that holds the key; a direction is 1 when the line leaves its card to the right, -1 to the left.
public readonly record struct DiagramEdge(
    DiagramPoint Start,
    DiagramPoint StartStub,
    DiagramPoint ControlStart,
    DiagramPoint ControlEnd,
    DiagramPoint EndStub,
    DiagramPoint End,
    double StartDirection,
    double EndDirection);

public sealed record DiagramColumn(string Name, string TypeName, bool PrimaryKey, bool ForeignKey, bool Nullable);

public sealed record DiagramTable(TableName Table, IReadOnlyList<DiagramColumn> Columns);

// From and To index the tables, the columns each table's columns. Optional: a key column takes NULL. Unique: at most
// one row points at each referenced row.
public sealed record DiagramRelation(
    string Name,
    int From,
    IReadOnlyList<int> FromColumns,
    int To,
    IReadOnlyList<int> ToColumns,
    bool Optional,
    bool Unique);

// Each table once, by name.
public sealed record DiagramNeighbours(IReadOnlyList<string> References, IReadOnlyList<string> ReferencedBy);

public readonly record struct DiagramKeyRow(int Table, int Row);

public readonly record struct DiagramTextSize(double Width, double Height);

// Badge is null for a column that is no key.
public readonly record struct DiagramRowText(DiagramTextSize? Badge, DiagramTextSize Name, DiagramTextSize TypeName);

// NameX is where each row's name starts from the card's left edge; a type ends PadX from its right edge.
public readonly record struct DiagramCardLayout(DiagramCardShape Shape, double NameX);

// The spacing a card's text is laid out with, and the widths past which a header, a name and a type are cut.
public sealed record DiagramTextMetrics(
    double PadX,
    double BadgeGap,
    double TypeGap,
    double MaxHeader,
    double MaxName,
    double MaxType,
    double BadgeScale);

// Tables read so far, of how many; Total is 0 while the list itself is read.
public readonly record struct DiagramReadProgress(long Done, long Total);

// The line of a relation after a card it touches moved.
public readonly record struct DiagramRoutedEdge(int Relation, DiagramEdge Edge);

// A schema's tables sorted by name and the foreign keys between them, as the core read them.
public sealed class SchemaDiagram : IDisposable
{
    private readonly Native.ErDiagram _diagram;

    internal SchemaDiagram(Native.ErDiagram diagram)
    {
        _diagram = diagram;
        Tables = [.. diagram.Tables().Select(Table)];
        Relations = [.. diagram.Relations().Select(Relation)];
    }

    public IReadOnlyList<DiagramTable> Tables { get; }

    public IReadOnlyList<DiagramRelation> Relations { get; }

    public DiagramNeighbours Neighbours(int table)
    {
        var found = _diagram.Neighbours(Position(table));
        return new DiagramNeighbours([.. found.References], [.. found.ReferencedBy]);
    }

    // The rows of every key the table holds or is pointed at by, at both ends, which a selected table marks.
    public IReadOnlyList<DiagramKeyRow> KeyRows(int table) =>
        [.. _diagram.KeyRows(Position(table)).Select(row => new DiagramKeyRow(Index(row.Table), Index(row.Row)))];

    public int? PositionOf(TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        return _diagram.PositionOf(Mapping.Table(table)) is { } at ? Index(at) : null;
    }

    // Shapes holds one per table. Each table kept names goes back where it was, the others in a column right of them;
    // with none named, the automatic layout places every table.
    public DiagramLayout Arrange(IReadOnlyList<DiagramCardShape> shapes, IReadOnlyDictionary<string, DiagramPoint>? kept)
    {
        ArgumentNullException.ThrowIfNull(shapes);
        Native.DiagramPlace[] places = kept is null
            ? []
            : [.. kept.Select(place => new Native.DiagramPlace(place.Key, Point(place.Value)))];
        return new DiagramLayout(_diagram.Arrange([.. shapes.Select(Shape)], places));
    }

    public void Dispose() => _diagram.Dispose();

    internal static uint Position(int index) => index < 0 ? uint.MaxValue : (uint)index;

    internal static int Index(uint position) => position > int.MaxValue ? int.MaxValue : (int)position;

    internal static Native.DiagramPoint Point(DiagramPoint point) => new(point.X, point.Y);

    internal static DiagramPoint Point(Native.DiagramPoint point) => new(point.X, point.Y);

    internal static Native.DiagramCardShape Shape(DiagramCardShape shape) =>
        new(shape.Width, shape.HeaderHeight, shape.RowHeight, Position(shape.Rows), shape.Footer);

    internal static DiagramCardShape Shape(Native.DiagramCardShape shape) =>
        new(shape.Width, shape.HeaderHeight, shape.RowHeight, Index(shape.Rows), shape.Footer);

    internal static DiagramRect Rect(Native.DiagramRect rect) => new(rect.X, rect.Y, rect.Width, rect.Height);

    internal static Native.DiagramRect Rect(DiagramRect rect) => new(rect.X, rect.Y, rect.Width, rect.Height);

    internal static DiagramEdge Edge(Native.DiagramEdge edge) => new(
        Point(edge.Start),
        Point(edge.StartStub),
        Point(edge.ControlStart),
        Point(edge.ControlEnd),
        Point(edge.EndStub),
        Point(edge.End),
        edge.StartDir,
        edge.EndDir);

    private static DiagramTable Table(Native.DiagramTableInfo table) => new(
        new TableName(table.Table.Schema, table.Table.Name),
        [.. table.Columns.Select(column => new DiagramColumn(
            column.Name, column.TypeName, column.PrimaryKey, column.ForeignKey, column.Nullable))]);

    private static DiagramRelation Relation(Native.DiagramRelationInfo relation) => new(
        relation.Name,
        Index(relation.From),
        [.. relation.FromColumns.Select(Index)],
        Index(relation.To),
        [.. relation.ToColumns.Select(Index)],
        relation.Optional,
        relation.Unique);
}

// Where each card and line of a diagram is, the order cards are drawn in and the area a view scrolls over. The core
// keeps the places; each call reads them as they stand.
public sealed class DiagramLayout : IDisposable
{
    private readonly Native.ErDiagramLayout _layout;

    internal DiagramLayout(Native.ErDiagramLayout layout)
    {
        _layout = layout;
    }

    public IReadOnlyList<DiagramCard> Cards() =>
        [.. _layout.Cards().Select(card => new DiagramCard(SchemaDiagram.Point(card.At), SchemaDiagram.Shape(card.Shape)))];

    // One per relation, in the diagram's order.
    public IReadOnlyList<DiagramEdge> Edges() => [.. _layout.Edges().Select(SchemaDiagram.Edge)];

    // The last is drawn on top.
    public IReadOnlyList<int> Order() => [.. _layout.Order().Select(SchemaDiagram.Index)];

    // The area a view scrolls over, which keeps the room a moved card left.
    public DiagramRect Extent => SchemaDiagram.Rect(_layout.Extent());

    // What the cards and lines cover now, with a margin round them, which Best Fit and an export show.
    public DiagramRect Bounds => SchemaDiagram.Rect(_layout.Bounds());

    // The user moved a table since the automatic layout placed them.
    public bool Moved => _layout.Moved();

    // A diagram read again keeps the area the one before it scrolled over.
    public void SetExtent(DiagramRect extent) => _layout.SetExtent(SchemaDiagram.Rect(extent));

    // The area takes in where the cards are now and keeps all it held; the shift is how far its corner moved.
    public DiagramPoint GrowExtent() => SchemaDiagram.Point(_layout.GrowExtent());

    // Every table back where the automatic layout places it.
    public void Arrange() => _layout.Arrange();

    // The lines of the relations the card is at an end of, after the move; none for a table not in the diagram.
    public IReadOnlyList<DiagramRoutedEdge> MoveCard(int table, DiagramPoint at) =>
    [
        .. _layout.MoveCard(SchemaDiagram.Position(table), SchemaDiagram.Point(at))
            .Select(routed => new DiagramRoutedEdge(SchemaDiagram.Index(routed.Relation), SchemaDiagram.Edge(routed.Edge))),
    ];

    public void Raise(int table) => _layout.Raise(SchemaDiagram.Position(table));

    // The card drawn last at the point wins.
    public int? Hit(DiagramPoint point) =>
        _layout.Hit(SchemaDiagram.Point(point)) is { } at ? SchemaDiagram.Index(at) : null;

    // Where every table is, by name, once one was moved; empty while the automatic layout's places stand.
    public IReadOnlyDictionary<string, DiagramPoint> KeptPlaces() =>
        _layout.KeptPlaces().ToDictionary(place => place.Table, place => SchemaDiagram.Point(place.At), StringComparer.Ordinal);

    // After the text was measured again; false when no card's shape changed.
    public bool Reshape(IReadOnlyList<DiagramCardShape> shapes)
    {
        ArgumentNullException.ThrowIfNull(shapes);
        return _layout.Reshape([.. shapes.Select(SchemaDiagram.Shape)]);
    }

    public void Dispose() => _layout.Dispose();
}

// The core's sizes, zoom steps and export rules for a diagram, which every app draws by.
public static class DiagramGeometry
{
    private static readonly Lazy<DiagramTextMetrics> s_metrics = new(() =>
    {
        var metrics = Native.CoreMethods.DiagramTextMetrics();
        return new DiagramTextMetrics(
            metrics.PadX,
            metrics.BadgeGap,
            metrics.TypeGap,
            metrics.MaxHeader,
            metrics.MaxName,
            metrics.MaxType,
            metrics.BadgeScale);
    });

    private static readonly Lazy<Native.DiagramZoomLevels> s_zoom = new(Native.CoreMethods.DiagramZoomRange);

    public static DiagramTextMetrics TextMetrics => s_metrics.Value;

    // The steps Zoom in and Zoom out take.
    public static IReadOnlyList<double> ZoomLevels => s_zoom.Value.Levels;

    public static double MinZoom => s_zoom.Value.Min;

    public static double MaxZoom => s_zoom.Value.Max;

    // A row's text is drawn from this zoom up; below it only the tables' names are.
    public static double DetailZoom => s_zoom.Value.Detail;

    // A card's shape from its measured text: as wide as its longest row and as tall as its rows.
    public static DiagramCardLayout LayOutCard(DiagramTextSize header, IReadOnlyList<DiagramRowText> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        var layout = Native.CoreMethods.DiagramLayOutCard(
            Size(header),
            [.. rows.Select(row => new Native.DiagramRowText(
                row.Badge is { } badge ? Size(badge) : null, Size(row.Name), Size(row.TypeName)))]);
        return new DiagramCardLayout(SchemaDiagram.Shape(layout.Shape), layout.NameX);
    }

    public static double ZoomIn(double zoom) => Native.CoreMethods.DiagramZoomIn(zoom);

    public static double ZoomOut(double zoom) => Native.CoreMethods.DiagramZoomOut(zoom);

    public static double ClampZoom(double zoom) => Native.CoreMethods.DiagramZoomClamp(zoom);

    // The zoom that shows a diagram of this size whole in the viewport, never past 100%.
    public static double FitZoom(double width, double height, double viewportWidth, double viewportHeight) =>
        Native.CoreMethods.DiagramZoomFit(width, height, viewportWidth, viewportHeight);

    // The zoom a new diagram opens at, and whether all of it shows there; else it opens on its top left corner.
    public static (double Zoom, bool Whole) OpeningZoom(
        double width, double height, double viewportWidth, double viewportHeight)
    {
        var opening = Native.CoreMethods.DiagramZoomOpening(width, height, viewportWidth, viewportHeight);
        return (opening.Zoom, opening.Whole);
    }

    // The zoom as a label shows it, a whole percent.
    public static int ZoomPercent(double zoom) => SchemaDiagram.Index(Native.CoreMethods.DiagramZoomPercent(zoom));

    // Pixels per diagram unit in a PNG of a diagram this size.
    public static double PngScale(double width, double height) => Native.CoreMethods.DiagramPngScale(width, height);

    // The name a save dialog offers for the schema's diagram, with the extension given without its dot.
    public static string FileName(string? schema, string extension)
    {
        ArgumentException.ThrowIfNullOrEmpty(extension);
        return Native.CoreMethods.DiagramFileName(schema, extension);
    }

    private static Native.DiagramTextSize Size(DiagramTextSize size) => new(size.Width, size.Height);
}
