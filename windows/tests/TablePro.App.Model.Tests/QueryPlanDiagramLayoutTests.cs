using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryPlanDiagramLayoutTests
{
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
        Assert.Equal(QueryPlanDiagramMetrics.NodeMinHeight, node.Rect.Height);
        Assert.True(layout.CanvasWidth > node.Rect.MaxX);
        Assert.True(layout.CanvasHeight > node.Rect.MaxY);
    }

    [Fact]
    public void ParentCentersOverNonOverlappingChildrenAndArrowsConnectEdges()
    {
        var root = Node("Hash Join", cost: 100, children:
        [
            Node("Seq Scan", relation: "orders", cost: 40, rows: 500, actualTime: 3.2),
            Node("Hash", children: [Node("Seq Scan", relation: "users", rows: 50)]),
        ]);

        var layout = new QueryPlanDiagramLayout(root);
        var placedRoot = layout.Nodes[0];
        var directChildren = layout.Nodes.Where(n => n.ParentId == placedRoot.Id).ToList();

        Assert.Equal(4, layout.Nodes.Count);
        Assert.Equal(3, layout.Arrows.Count);
        Assert.Equal(2, directChildren.Count);
        Assert.True(directChildren[0].Rect.MaxX + QueryPlanDiagramMetrics.HorizontalSpacing <= directChildren[1].Rect.X);
        Assert.Equal((directChildren[0].Rect.MidX + directChildren[1].Rect.MidX) / 2, placedRoot.Rect.MidX);

        foreach (var arrow in layout.Arrows)
        {
            var parent = layout.Nodes.First(n => n.Id == layout.Nodes.First(c => c.Id == arrow.Id).ParentId);
            var child = layout.Nodes.First(n => n.Id == arrow.Id);
            Assert.Equal(parent.Rect.MidX, arrow.Start.X);
            Assert.Equal(parent.Rect.MaxY, arrow.Start.Y);
            Assert.Equal(child.Rect.MidX, arrow.End.X);
            Assert.Equal(child.Rect.Y, arrow.End.Y);
        }
    }

    [Fact]
    public void StepWalksParentChildAndSiblings()
    {
        var root = Node("Root", children: [Node("Left"), Node("Right")]);
        var layout = new QueryPlanDiagramLayout(root);
        var rootId = layout.Nodes[0].Id;
        var leftId = layout.Nodes[1].Id;
        var rightId = layout.Nodes[2].Id;

        Assert.Equal(rootId, layout.Step(null, QueryPlanStepMove.FirstChild));
        Assert.Equal(leftId, layout.Step(rootId, QueryPlanStepMove.FirstChild));
        Assert.Equal(rightId, layout.Step(leftId, QueryPlanStepMove.NextSibling));
        Assert.Equal(leftId, layout.Step(rightId, QueryPlanStepMove.PreviousSibling));
        Assert.Equal(rootId, layout.Step(rightId, QueryPlanStepMove.Parent));
        Assert.Null(layout.Step(rootId, QueryPlanStepMove.Parent));
        Assert.Null(layout.Step(rightId, QueryPlanStepMove.NextSibling));
    }

    private static QueryPlanNode Node(
        string operation,
        string? relation = null,
        double? cost = null,
        long? rows = null,
        double? actualTime = null,
        QueryPlanNode[]? children = null) =>
        new(
            operation,
            null,
            relation,
            null,
            null,
            cost,
            rows,
            null,
            actualTime,
            null,
            null,
            null,
            null,
            new Dictionary<string, string>(),
            [],
            null,
            [],
            children ?? []);
}
