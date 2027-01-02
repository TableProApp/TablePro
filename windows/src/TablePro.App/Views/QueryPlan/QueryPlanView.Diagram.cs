using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal sealed partial class QueryPlanView
{
    private readonly SelectorBarItem _diagramItem = new();
    private readonly DiagramSurface _diagramCanvas = new()
    {
        TabFocusNavigation = KeyboardNavigationMode.Once,
    };

    private readonly ScrollViewer _diagramScroll = new()
    {
        Margin = new Thickness(4, 0, 4, 0),
        HorizontalScrollMode = ScrollMode.Auto,
        HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
        VerticalScrollMode = ScrollMode.Auto,
        VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        Visibility = Visibility.Collapsed,
    };

    private QueryPlanDiagramLayout? _diagramLayout;
    private readonly Dictionary<int, (DiagramCardView Host, Border Frame)> _diagramCards = [];
    private int? _selectedNodeId;

    private bool ShowsDiagram => ReferenceEquals(_modes.SelectedItem, _diagramItem);

    private void InitializeDiagram(Grid root)
    {
        _diagramItem.Text = Strings.Get("PlanDiagramMode");
        AutomationProperties.SetAutomationId(_diagramItem, "PlanDiagramMode");
        _modes.Items.Insert(1, _diagramItem);

        _diagramScroll.Content = _diagramCanvas;
        AutomationProperties.SetAutomationId(_diagramScroll, "PlanDiagram");
        AutomationProperties.SetName(_diagramScroll, Strings.Get("PlanDiagramName"));
        AutomationProperties.SetName(_diagramCanvas, Strings.Get("PlanDiagramName"));
        Grid.SetRow(_diagramScroll, 1);
        root.Children.Add(_diagramScroll);
    }

    private void ResetDiagramSelection() => _selectedNodeId = null;

    private void ClearDiagram()
    {
        _diagramLayout = null;
        _diagramCards.Clear();
        _diagramCanvas.Children.Clear();
        _diagramCanvas.Width = 0;
        _diagramCanvas.Height = 0;
        _selectedNodeId = null;
    }

    private void UpdateDiagramVisibility(bool diagram)
    {
        _diagramScroll.Visibility = diagram ? Visibility.Visible : Visibility.Collapsed;
        if (diagram)
        {
            BuildDiagram();
        }
    }

    private void BuildDiagram()
    {
        _diagramCards.Clear();
        _diagramCanvas.Children.Clear();
        if (_plan is not { } plan)
        {
            _diagramLayout = null;
            _diagramCanvas.Width = 0;
            _diagramCanvas.Height = 0;
            return;
        }

        var metric = _metric.SelectedItem is ComboBoxItem { Tag: PlanMetric chosen } ? chosen : PlanMetric.Cost;
        var layout = new QueryPlanDiagramLayout(plan.Root);
        _diagramLayout = layout;
        _diagramCanvas.Width = layout.CanvasWidth;
        _diagramCanvas.Height = layout.CanvasHeight;

        // Both Flatten and QueryPlanDiagramLayout walk the tree in identical pre-order (Ids 0..n-1).
        var rows = QueryPlanRows.Flatten(plan, metric);
        var headSize = QueryPlanDiagramMetrics.ArrowHeadSize;

        foreach (var arrow in layout.Arrows)
        {
            // Stop the stroke at the arrowhead base so translucent strokes do not double-blend inside the triangle.
            var endY = Math.Max(arrow.Start.Y, arrow.End.Y - headSize);
            var figure = new PathFigure { StartPoint = new Windows.Foundation.Point(arrow.Start.X, arrow.Start.Y) };
            figure.Segments.Add(new BezierSegment
            {
                Point1 = new Windows.Foundation.Point(arrow.Control1.X, arrow.Control1.Y),
                Point2 = new Windows.Foundation.Point(arrow.Control2.X, arrow.Control2.Y),
                Point3 = new Windows.Foundation.Point(arrow.End.X, endY),
            });
            var geometry = new PathGeometry();
            geometry.Figures.Add(figure);
            _diagramCanvas.Children.Add(new Microsoft.UI.Xaml.Shapes.Path
            {
                Style = ThemedStyles.PlanDiagramLine,
                Data = geometry,
            });

            var head = new Polygon
            {
                Style = ThemedStyles.PlanDiagramArrowHead,
                Points =
                [
                    new Windows.Foundation.Point(arrow.End.X, arrow.End.Y),
                    new Windows.Foundation.Point(arrow.HeadLeft.X, arrow.HeadLeft.Y),
                    new Windows.Foundation.Point(arrow.HeadRight.X, arrow.HeadRight.Y),
                ],
            };
            _diagramCanvas.Children.Add(head);
        }

        if (_selectedNodeId is not { } selected || layout.Nodes.All(n => n.Id != selected))
        {
            _selectedNodeId = layout.Nodes.Count > 0 ? layout.Nodes[0].Id : null;
        }

        foreach (var placed in layout.Nodes)
        {
            var rowInfo = placed.Id >= 0 && placed.Id < rows.Count ? rows[placed.Id] : null;
            var (host, frame) = BuildDiagramCard(placed, rowInfo?.Magnitude, rowInfo?.MetricText);
            Canvas.SetLeft(host, placed.Rect.X);
            Canvas.SetTop(host, placed.Rect.Y);
            _diagramCanvas.Children.Add(host);
            _diagramCards[placed.Id] = (host, frame);
        }
    }

    private (DiagramCardView Host, Border Frame) BuildDiagramCard(
        QueryPlanDiagramNode placed,
        double? magnitude,
        string? metricText)
    {
        var selected = _selectedNodeId == placed.Id;
        var secondaryStyle = (Style)Application.Current.Resources["SecondaryTextBlockStyle"];

        var stack = new StackPanel
        {
            Spacing = 2,
            Padding = new Thickness(
                QueryPlanDiagramMetrics.NodePadding,
                QueryPlanDiagramMetrics.NodePadding,
                QueryPlanDiagramMetrics.NodePadding,
                QueryPlanDiagramMetrics.NodePadding + 4),
        };
        stack.Children.Add(new TextBlock
        {
            Text = placed.Node.Operation,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            TextTrimming = TextTrimming.CharacterEllipsis,
        });

        if (placed.Node.Relation is { Length: > 0 } relation)
        {
            stack.Children.Add(new TextBlock
            {
                Text = relation,
                FontSize = 12,
                Style = secondaryStyle,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        var costOrRows = BuildCostRowsText(placed.Node, metricText);
        if (costOrRows.Length > 0)
        {
            stack.Children.Add(new TextBlock
            {
                Text = costOrRows,
                FontSize = 12,
                Style = secondaryStyle,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        if (placed.Node.ActualTotalTime is { } actualTime)
        {
            stack.Children.Add(new TextBlock
            {
                Text = Strings.Format("PlanNodeActualTime", actualTime),
                FontSize = 12,
                Style = secondaryStyle,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        var content = new Grid();
        content.Children.Add(stack);
        if (magnitude is { } value)
        {
            var fraction = Math.Clamp(value, 0, 1);
            var barStyle = fraction >= 0.5
                ? ThemedStyles.PlanBarCritical
                : fraction >= 0.2
                    ? ThemedStyles.PlanBarCaution
                    : ThemedStyles.PlanBarFill;
            var track = new Grid
            {
                Height = 3,
                Margin = new Thickness(4, 0, 4, 2),
                VerticalAlignment = VerticalAlignment.Bottom,
            };
            track.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(fraction, GridUnitType.Star) });
            track.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1 - fraction, GridUnitType.Star) });
            track.Children.Add(new Border { Style = barStyle, CornerRadius = new CornerRadius(2) });
            content.Children.Add(track);
        }

        var frame = new Border
        {
            CornerRadius = new CornerRadius(QueryPlanDiagramMetrics.CornerRadius),
            Style = selected ? ThemedStyles.PlanDiagramSelectedCard : ThemedStyles.PlanDiagramCard,
            Child = content,
        };
        var host = new DiagramCardView(placed.Id)
        {
            Width = placed.Rect.Width,
            MinHeight = placed.Rect.Height,
            IsSelected = selected,
            Content = frame,
        };
        var name = costOrRows.Length > 0 ? $"{placed.Node.Operation} {costOrRows}" : placed.Node.Operation;
        AutomationProperties.SetAutomationId(host, $"PlanDiagramNode_{placed.Id}");
        AutomationProperties.SetName(host, name);
        if (Details(placed.Node) is { Length: > 0 } details)
        {
            ToolTipService.SetToolTip(host, details);
        }

        host.PointerPressed += (_, _) => SelectDiagramNode(placed.Id, FocusState.Pointer);
        host.KeyDown += (_, args) =>
        {
            if (_diagramLayout is not { } layout)
            {
                return;
            }

            var move = args.Key switch
            {
                Windows.System.VirtualKey.Up => (QueryPlanStepMove?)QueryPlanStepMove.Parent,
                Windows.System.VirtualKey.Down => QueryPlanStepMove.FirstChild,
                Windows.System.VirtualKey.Left => QueryPlanStepMove.PreviousSibling,
                Windows.System.VirtualKey.Right => QueryPlanStepMove.NextSibling,
                _ => null,
            };
            if (move is { } step && layout.Step(placed.Id, step) is { } next)
            {
                args.Handled = true;
                SelectDiagramNode(next, FocusState.Keyboard);
            }
        };

        return (host, frame);
    }

    private void SelectDiagramNode(int id, FocusState focusState)
    {
        if (_selectedNodeId is { } previous && previous != id
            && _diagramCards.TryGetValue(previous, out var oldCard))
        {
            oldCard.Host.IsSelected = false;
            oldCard.Frame.Style = ThemedStyles.PlanDiagramCard;
        }

        _selectedNodeId = id;
        if (_diagramCards.TryGetValue(id, out var card))
        {
            card.Host.IsSelected = true;
            card.Frame.Style = ThemedStyles.PlanDiagramSelectedCard;
            card.Host.Focus(focusState);
            card.Host.StartBringIntoView();
        }
    }

    private static string BuildCostRowsText(QueryPlanNode node, string? metricText)
    {
        var parts = new List<string>(2);
        if (node.EstimatedTotalCost is { } cost)
        {
            parts.Add(Strings.Format("PlanNodeCost", cost));
        }

        if (node.EstimatedRows is { } rows)
        {
            parts.Add(Strings.Format("PlanNodeRows", rows));
        }

        if (parts.Count == 0 && metricText is { Length: > 0 } fallback)
        {
            parts.Add(fallback);
        }

        return string.Join(" · ", parts);
    }
}
