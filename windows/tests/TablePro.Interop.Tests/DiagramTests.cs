namespace TablePro.Interop.Tests;

public sealed class DiagramTests
{
    private static readonly DiagramCardShape Shape = new(200, 32, 24, 3, 4);

    [Fact]
    public async Task ASchemasTablesAreReadWithTheirKeys()
    {
        await using var database = await ShopAsync();
        var reported = new List<DiagramReadProgress>();

        using var diagram = await database.Session.ReadDiagramAsync(
            null, new SynchronousProgress(reported), TestContext.Current.CancellationToken);

        Assert.Equal<string>(
            ["customers", "order_items", "orders", "people"],
            [.. diagram.Tables.Select(table => table.Table.Name)]);
        var orders = diagram.Tables[2];
        Assert.Equal(new DiagramColumn("customer_id", "INTEGER", false, true, true), orders.Columns[1]);
        Assert.True(orders.Columns[0].PrimaryKey);
        var key = Assert.Single(diagram.Relations, relation => relation.From == 2);
        Assert.Equal((0, 1, 0), (key.To, key.FromColumns[0], key.ToColumns[0]));
        Assert.True(key.Optional);
        Assert.False(key.Unique);
        var items = Assert.Single(diagram.Relations, relation => relation.From == 1);
        Assert.Equal(2, items.To);
        Assert.False(items.Optional);
        var neighbours = diagram.Neighbours(2);
        Assert.Equal<string>(["customers"], neighbours.References);
        Assert.Equal<string>(["order_items"], neighbours.ReferencedBy);
        Assert.Equal<DiagramKeyRow>([new(0, 0), new(2, 1)], diagram.KeyRows(0));
        Assert.Equal(2, diagram.PositionOf(new TableName(null, "orders")));
        Assert.Null(diagram.PositionOf(new TableName(null, "missing")));
        Assert.Equal(new DiagramReadProgress(4, 4), reported[^1]);
    }

    [Fact]
    public async Task ALayoutPlacesMovesAndKeepsTheTables()
    {
        await using var database = await ShopAsync();
        using var diagram = await database.Session.ReadDiagramAsync(
            null, cancellationToken: TestContext.Current.CancellationToken);
        DiagramCardShape[] shapes = [Shape, Shape, Shape, Shape];

        using var layout = diagram.Arrange(shapes, null);

        Assert.Equal(4, layout.Cards().Count);
        Assert.Equal(2, layout.Edges().Count);
        Assert.Equal<int>([0, 1, 2, 3], layout.Order());
        Assert.False(layout.Moved);
        Assert.Empty(layout.KeptPlaces());
        Assert.Equal(layout.Extent, layout.Bounds);

        var routed = layout.MoveCard(0, new DiagramPoint(-600, 0));

        Assert.Equal(new DiagramPoint(-600, 0), layout.Cards()[0].At);
        Assert.Equal(layout.Edges()[routed.Single().Relation], routed.Single().Edge);
        Assert.Equal(-600 - 40, layout.Bounds.X);
        Assert.True(layout.GrowExtent().X > 0, "the area grows to the left");
        Assert.True(layout.Moved);
        var kept = layout.KeptPlaces();
        Assert.Equal(new DiagramPoint(-600, 0), kept["customers"]);
        layout.Raise(0);
        Assert.Equal(0, layout.Order()[^1]);
        Assert.Equal(0, layout.Hit(new DiagramPoint(-590, 10)));
        Assert.Null(layout.Hit(new DiagramPoint(-5000, -5000)));

        using var again = diagram.Arrange(shapes, kept);
        Assert.True(again.Moved);
        Assert.Equal(new DiagramPoint(-600, 0), again.Cards()[0].At);

        layout.Arrange();
        Assert.False(layout.Moved);
        Assert.False(layout.Reshape(shapes));
        Assert.True(layout.Reshape([Shape with { Width = 300 }, Shape, Shape, Shape]));
        Assert.Empty(layout.MoveCard(9, new DiagramPoint(0, 0)));
    }

    [Fact]
    public async Task AStoppedReadThrowsCancelled()
    {
        await using var database = await ShopAsync();
        using var stop = new CancellationTokenSource();
        await stop.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => database.Session.ReadDiagramAsync("main", cancellationToken: stop.Token));
    }

    [Fact]
    public void TheCoresGeometryLaysOutACardAndStepsTheZoom()
    {
        var metrics = DiagramGeometry.TextMetrics;
        var layout = DiagramGeometry.LayOutCard(
            new DiagramTextSize(60, 18),
            [new DiagramRowText(new DiagramTextSize(14, 12), new DiagramTextSize(200, 18), new DiagramTextSize(80, 18))]);

        Assert.Equal(metrics.PadX + 14 + metrics.BadgeGap, layout.NameX);
        Assert.Equal(Math.Ceiling(layout.NameX + 200 + metrics.TypeGap + 80 + metrics.PadX), layout.Shape.Width);
        Assert.Equal(1, layout.Shape.Rows);
        Assert.Equal(1.1, DiagramGeometry.ZoomIn(1.0));
        Assert.Equal(0.9, DiagramGeometry.ZoomOut(1.0));
        Assert.Equal(0.1, DiagramGeometry.ZoomLevels[0]);
        Assert.Equal(DiagramGeometry.MaxZoom, DiagramGeometry.ClampZoom(99));
        Assert.Equal(0.5, DiagramGeometry.FitZoom(2000, 1000, 1000, 1000));
        Assert.Equal((0.875, true), DiagramGeometry.OpeningZoom(1600, 600, 1400, 800));
        Assert.Equal(67, DiagramGeometry.ZoomPercent(0.666));
        Assert.Equal(2.0, DiagramGeometry.PngScale(1000, 800));
        Assert.Equal("sales-er-diagram.png", DiagramGeometry.FileName("sales", "png"));
        Assert.Equal("er-diagram.svg", DiagramGeometry.FileName(null, "svg"));
    }

    // customers <- orders <- order_items, with people from SqliteDatabase on its own.
    private static async Task<SqliteDatabase> ShopAsync()
    {
        var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT)");
        await database.ExecuteAsync(
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers (id), total REAL)");
        await database.ExecuteAsync(
            "CREATE TABLE order_items (id INTEGER PRIMARY KEY, order_id INTEGER NOT NULL REFERENCES orders (id))");
        return database;
    }

    // Progress<T> posts to the thread pool, which could report after the read returned.
    private sealed class SynchronousProgress(List<DiagramReadProgress> reported) : IProgress<DiagramReadProgress>
    {
        public void Report(DiagramReadProgress value) => reported.Add(value);
    }
}
