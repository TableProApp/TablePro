using System.Globalization;
using Microsoft.UI;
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
    private readonly Canvas _diagramCanvas = new();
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
    private readonly Dictionary<int, Border> _diagramCards = [];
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
        Grid.SetRow(_diagramScroll, 1);
        root.Children.Add(_diagramScroll);

        ActualThemeChanged += (_, _) =>
        {
            if (ShowsDiagram)
            {
                BuildDiagram();
            }
        };
    }

    private void ClearDiagram()
    {
        _diagramLayout = null;
        _diagramCards.Clear();
        _diagramCanvas.Children.Clear();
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
            return;
        }

        var metric = _metric.SelectedItem is ComboBoxItem { Tag: PlanMetric chosen } ? chosen : PlanMetric.Cost;
        var layout = new QueryPlanDiagramLayout(plan.Root);
        _diagramLayout = layout;
        _diagramCanvas.Width = layout.CanvasWidth;
        _diagramCanvas.Height = layout.CanvasHeight;

        var rowsByNode = QueryPlanRows.Flatten(plan, metric)
            .ToDictionary(row => row.Node);
        var lineColor = ActualTheme == ElementTheme.Dark
            ? Windows.UI.Color.FromArgb(140, 200, 200, 200)
            : Windows.UI.Color.FromArgb(150, 90, 90, 90);
        var lineBrush = new SolidColorBrush(lineColor);

        foreach (var arrow in layout.Arrows)
        {
            var figure = new PathFigure { StartPoint = new Windows.Foundation.Point(arrow.Start.X, arrow.Start.Y) };
            figure.Segments.Add(new BezierSegment
            {
                Point1 = new Windows.Foundation.Point(arrow.Control1.X, arrow.Control1.Y),
                Point2 = new Windows.Foundation.Point(arrow.Control2.X, arrow.Control2.Y),
                Point3 = new Windows.Foundation.Point(arrow.End.X, arrow.End.Y),
            });
            var geometry = new PathGeometry();
            geometry.Figures.Add(figure);
            _diagramCanvas.Children.Add(new Microsoft.UI.Xaml.Shapes.Path
            {
                Stroke = lineBrush,
                StrokeThickness = 1.5,
                Data = geometry,
            });

            var head = new Polygon
            {
                Fill = lineBrush,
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
            rowsByNode.TryGetValue(placed.Node, out var rowInfo);
            var card = BuildDiagramCard(placed, rowInfo?.Magnitude, rowInfo?.MetricText);
            Canvas.SetLeft(card, placed.Rect.X);
            Canvas.SetTop(card, placed.Rect.Y);
            _diagramCanvas.Children.Add(card);
            _diagramCards[placed.Id] = card;
        }
    }

    private Border BuildDiagramCard(QueryPlanDiagramNode placed, double? magnitude, string? metricText)
    {
        var dark = ActualTheme == ElementTheme.Dark;
        var selected = _selectedNodeId == placed.Id;
        var background = dark
            ? Windows.UI.Color.FromArgb(255, 42, 42, 42)
            : Windows.UI.Color.FromArgb(255, 250, 250, 250);
        var borderColor = selected
            ? (dark ? Windows.UI.Color.FromArgb(255, 96, 205, 255) : Windows.UI.Color.FromArgb(255, 0, 103, 192))
            : (dark ? Windows.UI.Color.FromArgb(255, 76, 76, 76) : Windows.UI.Color.FromArgb(255, 210, 210, 210));
        var secondaryColor = dark
            ? Windows.UI.Color.FromArgb(200, 255, 255, 255)
            : Windows.UI.Color.FromArgb(165, 0, 0, 0);
        var secondaryBrush = new SolidColorBrush(secondaryColor);

        var stack = new StackPanel
        {
            Spacing = 2,
            Padding = new Thickness(QueryPlanDiagramMetrics.NodePadding),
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
                Foreground = secondaryBrush,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        var costOrRows = BuildCostRowsText(placed.Node, metricText);
        if (costOrRows.Length > 0)
        {
            stack.Children.Add(new TextBlock
            {
                Text = costOrRows,
                FontSize = 11,
                Foreground = secondaryBrush,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        if (placed.Node.ActualTotalTime is { } actualTime)
        {
            stack.Children.Add(new TextBlock
            {
                Text = Strings.Format("PlanNodeActualTime", actualTime),
                FontSize = 11,
                Foreground = secondaryBrush,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        var content = new Grid();
        content.Children.Add(stack);
        if (magnitude is { } value)
        {
            var fraction = Math.Clamp(value, 0, 1);
            var barColor = fraction >= 0.5
                ? (dark ? Windows.UI.Color.FromArgb(255, 255, 153, 164) : Windows.UI.Color.FromArgb(255, 196, 43, 28))
                : fraction >= 0.2
                    ? (dark ? Windows.UI.Color.FromArgb(255, 252, 225, 0) : Windows.UI.Color.FromArgb(255, 157, 93, 0))
                    : (dark ? Windows.UI.Color.FromArgb(255, 96, 205, 255) : Windows.UI.Color.FromArgb(255, 0, 103, 192));
            var track = new Grid
            {
                Height = 3,
                VerticalAlignment = VerticalAlignment.Bottom,
            };
            track.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(fraction, GridUnitType.Star) });
            track.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1 - fraction, GridUnitType.Star) });
            track.Children.Add(new Border { Background = new SolidColorBrush(barColor) });
            content.Children.Add(track);
        }

        var card = new Border
        {
            Width = placed.Rect.Width,
            Height = placed.Rect.Height,
            CornerRadius = new CornerRadius(QueryPlanDiagramMetrics.CornerRadius),
            Background = new SolidColorBrush(background),
            BorderBrush = new SolidColorBrush(borderColor),
            BorderThickness = new Thickness(selected ? 2 : 1),
            IsTabStop = true,
            UseSystemFocusVisuals = true,
            Child = content,
        };
        var name = costOrRows.Length > 0 ? $"{placed.Node.Operation} {costOrRows}" : placed.Node.Operation;
        AutomationProperties.SetName(card, name);
        if (Details(placed.Node) is { Length: > 0 } details)
        {
            ToolTipService.SetToolTip(card, details);
        }

        card.PointerPressed += (_, _) =>
        {
            SelectDiagramNode(placed.Id, focus: true);
        };
        card.KeyDown += (_, args) =>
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
                SelectDiagramNode(next, focus: true);
            }
        };

        return card;
    }

    private void SelectDiagramNode(int id, bool focus)
    {
        if (_selectedNodeId == id && !focus)
        {
            return;
        }

        _selectedNodeId = id;
        BuildDiagram();
        if (focus && _diagramCards.TryGetValue(id, out var card))
        {
            card.Focus(FocusState.Keyboard);
            card.StartBringIntoView();
        }
    }

    private static string BuildCostRowsText(QueryPlanNode node, string? metricText)
    {
        var parts = new List<string>(2);
        if (node.EstimatedTotalCost is { } cost)
        {
            parts.Add(string.Format(CultureInfo.CurrentCulture, "cost {0:N1}", cost));
        }

        if (node.EstimatedRows is { } rows)
        {
            parts.Add(string.Format(CultureInfo.CurrentCulture, "rows {0:N0}", rows));
        }

        if (parts.Count == 0 && metricText is { Length: > 0 } fallback)
        {
            parts.Add(fallback);
        }

        return string.Join(" · ", parts);
    }
}
