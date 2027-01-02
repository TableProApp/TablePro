using TablePro.Interop;

namespace TablePro.App.Model;

public static class QueryPlanDiagramMetrics
{
    public const double NodeWidth = 200;
    public const double NodeMinHeight = 56;
    public const double HorizontalSpacing = 24;
    public const double VerticalSpacing = 40;
    public const double NodePadding = 8;
    public const double CornerRadius = 6;
    public const double ArrowHeadSize = 6;
}

public readonly record struct PlanPoint(double X, double Y);

public readonly record struct PlanRect(double X, double Y, double Width, double Height)
{
    public double MidX => X + (Width / 2);

    public double MaxX => X + Width;

    public double MaxY => Y + Height;
}

public enum QueryPlanStepMove
{
    Parent,
    FirstChild,
    PreviousSibling,
    NextSibling,
}

public sealed record QueryPlanDiagramNode(int Id, QueryPlanNode Node, PlanRect Rect, int? ParentId);

public sealed record QueryPlanDiagramArrow(
    int Id,
    PlanPoint Start,
    PlanPoint End,
    PlanPoint Control1,
    PlanPoint Control2,
    PlanPoint HeadLeft,
    PlanPoint HeadRight);

// Pure geometry for the EXPLAIN plan diagram: one row per tree depth, children centered under their parent.
public sealed class QueryPlanDiagramLayout
{
    public QueryPlanDiagramLayout(QueryPlanNode root)
    {
        ArgumentNullException.ThrowIfNull(root);
        var rowOffsets = ComputeRowOffsets(root);
        var nextId = 0;
        var nodes = Position(root, depth: 0, xOffset: 0, parentId: null, rowOffsets, ref nextId);
        Nodes = nodes;
        CanvasWidth = ComputeCanvasWidth(nodes);
        CanvasHeight = ComputeCanvasHeight(nodes);
        Arrows = BuildArrows(nodes);
    }

    public IReadOnlyList<QueryPlanDiagramNode> Nodes { get; }

    public IReadOnlyList<QueryPlanDiagramArrow> Arrows { get; }

    public double CanvasWidth { get; }

    public double CanvasHeight { get; }

    public static double NodeHeight(QueryPlanNode node)
    {
        ArgumentNullException.ThrowIfNull(node);
        // Line heights follow WinUI 3 defaults (14 px semibold title, 12 px body lines, 2 px spacing) plus bar room.
        double height = 22;
        if (node.Relation is { Length: > 0 })
        {
            height += 18;
        }

        if (node.EstimatedTotalCost is not null || node.EstimatedRows is not null || node.CostFraction is not null)
        {
            height += 18;
        }

        if (node.ActualTotalTime is not null)
        {
            height += 18;
        }

        return Math.Max(
            QueryPlanDiagramMetrics.NodeMinHeight,
            height + (QueryPlanDiagramMetrics.NodePadding * 2) + 4);
    }

    // Walks the drawn tree with arrow keys; with nothing selected any move starts at the root.
    public int? Step(int? selectedId, QueryPlanStepMove move)
    {
        if (Nodes.Count == 0)
        {
            return null;
        }

        if (selectedId is not { } id || Nodes.FirstOrDefault(n => n.Id == id) is not { } current)
        {
            return Nodes[0].Id;
        }

        switch (move)
        {
            case QueryPlanStepMove.Parent:
                return current.ParentId;
            case QueryPlanStepMove.FirstChild:
                return Nodes.FirstOrDefault(n => n.ParentId == id)?.Id;
            case QueryPlanStepMove.PreviousSibling:
            case QueryPlanStepMove.NextSibling:
                var siblings = Nodes.Where(n => n.ParentId == current.ParentId).ToList();
                var index = siblings.FindIndex(n => n.Id == id);
                if (index < 0)
                {
                    return null;
                }

                var target = move == QueryPlanStepMove.NextSibling ? index + 1 : index - 1;
                return target >= 0 && target < siblings.Count ? siblings[target].Id : null;
            default:
                return null;
        }
    }

    private static List<double> ComputeRowOffsets(QueryPlanNode root)
    {
        var heights = new List<double>();
        Measure(root, depth: 0, heights);
        var offsets = new List<double>(heights.Count);
        var top = QueryPlanDiagramMetrics.VerticalSpacing;
        foreach (var height in heights)
        {
            offsets.Add(top);
            top += height + QueryPlanDiagramMetrics.VerticalSpacing;
        }

        return offsets;
    }

    private static void Measure(QueryPlanNode node, int depth, List<double> heights)
    {
        var height = NodeHeight(node);
        if (depth < heights.Count)
        {
            heights[depth] = Math.Max(heights[depth], height);
        }
        else
        {
            heights.Add(height);
        }

        foreach (var child in node.Children)
        {
            Measure(child, depth + 1, heights);
        }
    }

    private static List<QueryPlanDiagramNode> Position(
        QueryPlanNode node,
        int depth,
        double xOffset,
        int? parentId,
        IReadOnlyList<double> rowOffsets,
        ref int nextId)
    {
        var id = nextId++;
        var height = NodeHeight(node);
        var top = depth < rowOffsets.Count ? rowOffsets[depth] : QueryPlanDiagramMetrics.VerticalSpacing;
        if (node.Children.Count == 0)
        {
            var rect = new PlanRect(
                xOffset + QueryPlanDiagramMetrics.HorizontalSpacing,
                top,
                QueryPlanDiagramMetrics.NodeWidth,
                height);
            return [new QueryPlanDiagramNode(id, node, rect, parentId)];
        }

        var children = new List<QueryPlanDiagramNode>();
        var currentX = xOffset;
        foreach (var child in node.Children)
        {
            var placed = Position(child, depth + 1, currentX, id, rowOffsets, ref nextId);
            currentX += SubtreeWidth(placed) + QueryPlanDiagramMetrics.HorizontalSpacing;
            children.AddRange(placed);
        }

        var directChildren = children.Where(item => item.ParentId == id).ToList();
        var centerX = (directChildren[0].Rect.MidX + directChildren[^1].Rect.MidX) / 2;
        var parentRect = new PlanRect(
            centerX - (QueryPlanDiagramMetrics.NodeWidth / 2),
            top,
            QueryPlanDiagramMetrics.NodeWidth,
            height);
        var result = new List<QueryPlanDiagramNode>(children.Count + 1)
        {
            new(id, node, parentRect, parentId),
        };
        result.AddRange(children);
        return result;
    }

    private static double SubtreeWidth(List<QueryPlanDiagramNode> nodes)
    {
        if (nodes.Count == 0)
        {
            return QueryPlanDiagramMetrics.NodeWidth;
        }

        var minX = nodes.Min(item => item.Rect.X);
        var maxX = nodes.Max(item => item.Rect.MaxX);
        return maxX - minX;
    }

    private static double ComputeCanvasWidth(List<QueryPlanDiagramNode> nodes) =>
        nodes.Count == 0 ? 400 : nodes.Max(item => item.Rect.MaxX) + (QueryPlanDiagramMetrics.HorizontalSpacing * 2);

    private static double ComputeCanvasHeight(List<QueryPlanDiagramNode> nodes) =>
        nodes.Count == 0 ? 300 : nodes.Max(item => item.Rect.MaxY) + (QueryPlanDiagramMetrics.VerticalSpacing * 2);

    private static List<QueryPlanDiagramArrow> BuildArrows(List<QueryPlanDiagramNode> nodes)
    {
        var byId = nodes.ToDictionary(item => item.Id);
        var headSize = QueryPlanDiagramMetrics.ArrowHeadSize;
        var arrows = new List<QueryPlanDiagramArrow>();
        foreach (var node in nodes)
        {
            if (node.ParentId is not { } parentId || !byId.TryGetValue(parentId, out var parent))
            {
                continue;
            }

            var start = new PlanPoint(parent.Rect.MidX, parent.Rect.MaxY);
            var end = new PlanPoint(node.Rect.MidX, node.Rect.Y);
            var midY = (start.Y + end.Y) / 2;
            arrows.Add(new QueryPlanDiagramArrow(
                node.Id,
                start,
                end,
                new PlanPoint(start.X, midY),
                new PlanPoint(end.X, midY),
                new PlanPoint(end.X - headSize, end.Y - headSize),
                new PlanPoint(end.X + headSize, end.Y - headSize)));
        }

        return arrows;
    }
}
