using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryPlanDiagramLayoutTests
{
    [Fact]
    public void NullRootThrowsArgumentNullException()
    {
        Assert.Throws<ArgumentNullException>(() => new QueryPlanDiagramLayout(null!));
        Assert.Throws<ArgumentNullException>(() => QueryPlanDiagramLayout.NodeHeight(null!));
    }

    [Fact]
    public void SingleNodeStartsWithinCanvasWithNoArrows()
    {
        var layout = new QueryPlanDiagramLayout(Node("Seq Scan", relation: "users", cost: 12.5, rows: 100));

        var node = Assert.Single(layout.Nodes);
        Assert.Empty(layout.Arrows);
        Assert.Null(node.ParentId);
        Assert.Equal(QueryPlanDiagramMetrics.HorizontalSpacing, node.Rect.X);
        Assert.Equal(QueryPlanDiagramMetrics.VerticalSpacing, node.Rect.Y);
        Assert.Equal(QueryPlanDiagramMetrics.NodeWidth, node.Rect.Width);
        Assert.True(node.Rect.Height >= QueryPlanDiagramMetrics.NodeMinHeight);
        Assert.True(layout.CanvasWidth > node.Rect.MaxX);
        Assert.True(layout.CanvasHeight > node.Rect.MaxY);
    }

    [Fact]
    public void SingleChildChainAlignsVertically()
    {
        var root = Node("Limit", children: [Node("Sort", children: [Node("Seq Scan", relation: "items")])]);

        var layout = new QueryPlanDiagramLayout(root);

        Assert.Equal(3, layout.Nodes.Count);
        Assert.Equal(2, layout.Arrows.Count);
        Assert.All(layout.Arrows, arrow =>
        {
            Assert.Equal(arrow.Start.X, arrow.End.X);
            Assert.Equal(arrow.Start.X, arrow.Control1.X);
            Assert.Equal(arrow.End.X, arrow.Control2.X);
            Assert.Equal((arrow.Start.Y + arrow.End.Y) / 2, arrow.Control1.Y);
            Assert.Equal(arrow.Control1.Y, arrow.Control2.Y);
            Assert.Equal(arrow.End.X - QueryPlanDiagramMetrics.ArrowHeadSize, arrow.HeadLeft.X);
            Assert.Equal(arrow.End.X + QueryPlanDiagramMetrics.ArrowHeadSize, arrow.HeadRight.X);
            Assert.Equal(arrow.End.Y - QueryPlanDiagramMetrics.ArrowHeadSize, arrow.HeadLeft.Y);
            Assert.Equal(arrow.End.Y - QueryPlanDiagramMetrics.ArrowHeadSize, arrow.HeadRight.Y);
        });
    }

    [Fact]
    public void WideAsymmetricTreeHasNoOverlappingNodesAndCentersParents()
    {
        var root = Node("Append", children:
        [
            Node("Seq Scan", relation: "a", cost: 10),
            Node("Hash Join", children:
            [
                Node("Seq Scan", relation: "b1"),
                Node("Seq Scan", relation: "b2"),
                Node("Seq Scan", relation: "b3"),
            ]),
            Node("Index Scan", relation: "c", rows: 5, actualTime: 0.4),
        ]);

        var layout = new QueryPlanDiagramLayout(root);
        var placedRoot = layout.Nodes[0];
        var directChildren = layout.Nodes.Where(n => n.ParentId == placedRoot.Id).ToList();

        Assert.Equal(7, layout.Nodes.Count);
        Assert.Equal(6, layout.Arrows.Count);
        Assert.Equal(3, directChildren.Count);
        Assert.Equal((directChildren[0].Rect.MidX + directChildren[^1].Rect.MidX) / 2, placedRoot.Rect.MidX);

        for (var i = 0; i < layout.Nodes.Count; i++)
        {
            for (var j = i + 1; j < layout.Nodes.Count; j++)
            {
                var a = layout.Nodes[i].Rect;
                var b = layout.Nodes[j].Rect;
                var separated = a.MaxX <= b.X || b.MaxX <= a.X || a.MaxY <= b.Y || b.MaxY <= a.Y;
                Assert.True(separated, $"Nodes {i} and {j} overlap: {a} vs {b}");
            }
        }
    }

    [Fact]
    public void NodeHeightGrowsForEachShownLineAndCostFractionFallback()
    {
        var minimal = QueryPlanDiagramLayout.NodeHeight(Node("Seq Scan", relation: ""));
        var withRelation = QueryPlanDiagramLayout.NodeHeight(Node("Seq Scan", relation: "users"));
        var withFraction = QueryPlanDiagramLayout.NodeHeight(Node("Seq Scan", costFraction: 0.5));
        var full = QueryPlanDiagramLayout.NodeHeight(
            Node("Seq Scan", relation: "users", cost: 20, rows: 10, actualTime: 1.5));

        Assert.Equal(QueryPlanDiagramMetrics.NodeMinHeight, minimal);
        Assert.True(withRelation >= minimal);
        Assert.True(withFraction >= minimal);
        Assert.True(full > withRelation);
        Assert.True(full > withFraction);
    }

    [Fact]
    public void StepWalksParentChildAndSiblingsAndHandlesEdges()
    {
        var root = Node("Root", children: [Node("Left"), Node("Right")]);
        var layout = new QueryPlanDiagramLayout(root);
        var rootId = layout.Nodes[0].Id;
        var leftId = layout.Nodes[1].Id;
        var rightId = layout.Nodes[2].Id;

        Assert.Equal(rootId, layout.Step(null, QueryPlanStepMove.FirstChild));
        Assert.Equal(rootId, layout.Step(999, QueryPlanStepMove.NextSibling));
        Assert.Equal(leftId, layout.Step(rootId, QueryPlanStepMove.FirstChild));
        Assert.Equal(rightId, layout.Step(leftId, QueryPlanStepMove.NextSibling));
        Assert.Equal(leftId, layout.Step(rightId, QueryPlanStepMove.PreviousSibling));
        Assert.Equal(rootId, layout.Step(rightId, QueryPlanStepMove.Parent));
        Assert.Null(layout.Step(rootId, QueryPlanStepMove.Parent));
        Assert.Null(layout.Step(rootId, QueryPlanStepMove.NextSibling));
        Assert.Null(layout.Step(rootId, QueryPlanStepMove.PreviousSibling));
        Assert.Null(layout.Step(leftId, QueryPlanStepMove.PreviousSibling));
        Assert.Null(layout.Step(leftId, QueryPlanStepMove.FirstChild));
        Assert.Null(layout.Step(rightId, QueryPlanStepMove.NextSibling));
    }

    private static QueryPlanNode Node(
        string operation,
        string? relation = null,
        double? cost = null,
        long? rows = null,
        double? actualTime = null,
        double? costFraction = null,
        QueryPlanNode[]? children = null) =>
        new(
            Operation: operation,
            Relation: relation,
            Schema: null,
            Alias: null,
            EstimatedStartupCost: null,
            EstimatedTotalCost: cost,
            EstimatedRows: rows,
            EstimatedWidth: null,
            ActualStartupTime: null,
            ActualTotalTime: actualTime,
            ActualRows: null,
            ActualLoops: null,
            CostFraction: costFraction,
            Properties: new Dictionary<string, string>(),
            Warnings: [],
            ReportedTotalActualRows: null,
            MissingIndexes: [],
            Children: children ?? []);
}
