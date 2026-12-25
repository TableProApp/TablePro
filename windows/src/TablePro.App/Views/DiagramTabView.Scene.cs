using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.Foundation;
using Windows.System;
using XamlPath = Microsoft.UI.Xaml.Shapes.Path;
using XamlRectangle = Microsoft.UI.Xaml.Shapes.Rectangle;

namespace TablePro.App.Views;

// The cards and lines on screen: each card a focusable element where the core placed it, each key two paths.
public sealed partial class DiagramTabView
{
    private const double DragThreshold = 4;
    private const double MoveStep = 20;
    private const int EdgeLayer = 0;
    private const int SelectedEdgeLayer = 1;
    private const int CardLayer = 10;

    private readonly List<CardVisual> _cards = [];
    private readonly List<EdgeVisual> _edges = [];
    private readonly HashSet<int> _marked = [];
    private SchemaDiagram? _diagram;
    private DiagramLayout? _layout;
    private IReadOnlyList<DiagramCardLabels> _labels = [];
    private DiagramRect _area;
    private int? _selected;
    private int _topLayer = CardLayer;
    private bool _opening;
    private bool _detail = true;
    private CardDrag? _drag;
    private PanDrag? _pan;

    // A refresh keeps where the user put the tables and the area the view scrolled over; the first read takes a
    // reopened tab's places and picks its zoom.
    private void Build(SchemaDiagram diagram)
    {
        var selected = _selected is { } index && _diagram is { } shown && index < shown.Tables.Count
            ? shown.Tables[index].Table
            : null;
        var kept = _layout is { } old ? (old.Moved ? old.KeptPlaces() : null) : _model.Places;
        var area = _layout?.Extent;
        _layout?.Dispose();
        _drag = null;
        _pan = null;
        _surface.Children.Clear();
        _cards.Clear();
        _edges.Clear();
        _marked.Clear();
        _selected = null;
        _diagram = diagram;
        _labels = [.. diagram.Tables.Select(_text.LayOut)];
        var layout = diagram.Arrange([.. _labels.Select(label => label.Layout.Shape)], kept is { Count: > 0 } ? kept : null);
        _layout = layout;
        if (area is { } previous)
        {
            layout.SetExtent(previous);
        }

        var cards = layout.Cards();
        var edges = layout.Edges();
        for (var at = 0; at < edges.Count && at < diagram.Relations.Count; at++)
        {
            _edges.Add(MakeEdge(at, edges[at]));
        }

        for (var at = 0; at < cards.Count && at < diagram.Tables.Count; at++)
        {
            _cards.Add(MakeCard(diagram, at, cards[at].Shape));
        }

        var order = layout.Order();
        for (var at = 0; at < order.Count; at++)
        {
            if (order[at] < _cards.Count)
            {
                Canvas.SetZIndex(_cards[order[at]].View, CardLayer + at);
            }
        }

        _topLayer = CardLayer + order.Count;
        Place(layout.Extent);
        if (area is null)
        {
            _opening = true;
            OpenAtItsZoom();
        }
        else
        {
            GrowArea();
        }

        if (selected is not null && diagram.PositionOf(selected) is { } again)
        {
            Select(again);
        }

        _model.Places = layout.Moved ? layout.KeptPlaces() : null;
    }

    private EdgeVisual MakeEdge(int relation, DiagramEdge edge)
    {
        var visual = new EdgeVisual(NewPath(filled: false), NewPath(filled: false), NewPath(filled: true));
        Reroute(relation, visual, edge);
        foreach (var path in visual.Paths)
        {
            Canvas.SetZIndex(path, EdgeLayer);
            _surface.Children.Add(path);
        }

        return visual;
    }

    private XamlPath NewPath(bool filled) => new()
    {
        Stroke = _lineBrush,
        StrokeThickness = DiagramMarks.LineWidth,
        StrokeStartLineCap = PenLineCap.Round,
        StrokeEndLineCap = PenLineCap.Round,
        Fill = filled ? _cardBrush : null,
        IsHitTestVisible = false,
    };

    private void Reroute(int relation, EdgeVisual visual, DiagramEdge edge)
    {
        if (_diagram is not { } diagram || relation >= diagram.Relations.Count)
        {
            return;
        }

        var found = diagram.Relations[relation];
        var marks = DiagramMarks.Of(edge, found.Optional, found.Unique);
        visual.Line.Data = LineGeometry(edge);
        visual.Marks.Data = MarksGeometry(marks);
        visual.Circles.Data = CirclesGeometry(marks);
    }

    private DiagramCardView MakeCardView(SchemaDiagram diagram, int index, CardParts parts)
    {
        var table = diagram.Tables[index];
        var view = new DiagramCardView(index)
        {
            Content = parts.Root,
            Width = parts.Root.Width,
            Height = parts.Root.Height,
        };
        AutomationProperties.SetName(view, table.Table.Name);
        AutomationProperties.SetAutomationId(view, "DiagramTable_" + table.Table.Name);
        AutomationProperties.SetFullDescription(view, Describe(index));
        AutomationProperties.SetPositionInSet(view, index + 1);
        AutomationProperties.SetSizeOfSet(view, diagram.Tables.Count);
        view.GotFocus += OnCardGotFocus;
        view.PointerPressed += OnCardPressed;
        view.PointerMoved += OnCardMoved;
        view.PointerReleased += OnCardReleased;
        view.PointerCaptureLost += OnCardCaptureLost;
        view.DoubleTapped += OnCardDoubleTapped;
        view.ContextRequested += OnCardContextRequested;
        view.KeyDown += OnCardKeyDown;
        return view;
    }

    private CardVisual MakeCard(SchemaDiagram diagram, int index, DiagramCardShape shape)
    {
        var parts = CardCanvas(index, shape, _detail);
        var view = MakeCardView(diagram, index, parts);
        _surface.Children.Add(view);
        return new CardVisual(view, parts.Header, parts.Outline, parts.Rows, parts.Marks, shape);
    }

    // The card's drawing, on screen and in a PNG alike: fill, header, the marks of a selected table's keys, the rule
    // under the header, the text, then the outline over all of it.
    private CardParts CardCanvas(int index, DiagramCardShape shape, bool detail)
    {
        var labels = _labels[index];
        var metrics = _text.Metrics;
        var radius = DiagramSvg.CornerRadius;
        var root = new Canvas { Width = shape.Width, Height = shape.Height };
        root.Children.Add(new Border
        {
            Width = shape.Width,
            Height = shape.Height,
            CornerRadius = new CornerRadius(radius),
            Background = _cardBrush,
        });
        var header = new Border
        {
            Width = shape.Width,
            Height = shape.HeaderHeight,
            CornerRadius = new CornerRadius(radius, radius, 0, 0),
            Background = _headerBrush,
        };
        root.Children.Add(header);
        var marks = new Canvas();
        root.Children.Add(marks);
        var rule = new XamlRectangle { Width = shape.Width, Height = 1, Fill = _borderBrush };
        Canvas.SetTop(rule, shape.HeaderHeight - 1);
        root.Children.Add(rule);
        root.Children.Add(Label(labels.Header, DiagramTextStyle.Header, metrics.MaxHeader, _textBrush, metrics.PadX, 0, shape.HeaderHeight));
        var rows = new Canvas { Visibility = detail ? Visibility.Visible : Visibility.Collapsed };
        for (var row = 0; row < labels.Rows.Count && row < shape.Rows; row++)
        {
            var label = labels.Rows[row];
            var top = shape.HeaderHeight + (shape.RowHeight * row);
            if (label.Badge.Length > 0)
            {
                rows.Children.Add(Label(label.Badge, DiagramTextStyle.Badge, metrics.MaxName, _dimBrush, metrics.PadX, top, shape.RowHeight));
            }

            rows.Children.Add(Label(label.Name, DiagramTextStyle.Plain, metrics.MaxName, _textBrush, labels.Layout.NameX, top, shape.RowHeight));
            var typeWidth = Math.Min(_text.Measure(label.TypeName, DiagramTextStyle.Plain).Width, metrics.MaxType);
            rows.Children.Add(Label(
                label.TypeName, DiagramTextStyle.Plain, metrics.MaxType, _dimBrush, shape.Width - metrics.PadX - typeWidth, top, shape.RowHeight));
        }

        root.Children.Add(rows);
        var outline = new Border
        {
            Width = shape.Width,
            Height = shape.Height,
            CornerRadius = new CornerRadius(radius),
            BorderBrush = _borderBrush,
            BorderThickness = new Thickness(1),
        };
        root.Children.Add(outline);
        return new CardParts(root, header, outline, rows, marks);
    }

    private TextBlock Label(string text, DiagramTextStyle style, double max, Brush brush, double left, double top, double lineHeight)
    {
        var block = new TextBlock
        {
            Text = text,
            FontSize = DiagramText.FontSizeOf(style),
            FontWeight = DiagramText.Weight(style),
            Foreground = brush,
            MaxWidth = max,
            TextTrimming = TextTrimming.CharacterEllipsis,
            TextWrapping = TextWrapping.NoWrap,
            IsTextScaleFactorEnabled = false,
            IsHitTestVisible = false,
        };
        Canvas.SetLeft(block, left);
        Canvas.SetTop(block, top + ((lineHeight - _text.Measure(text, style).Height) / 2));
        return block;
    }

    // The scrolled area's corner is the surface's, so every element sits at its place less the corner.
    private void Place(DiagramRect extent)
    {
        _area = extent;
        _surface.Width = Math.Max(1, extent.Width);
        _surface.Height = Math.Max(1, extent.Height);
        if (_layout is not { } layout)
        {
            return;
        }

        var cards = layout.Cards();
        for (var at = 0; at < _cards.Count && at < cards.Count; at++)
        {
            PlaceCard(at, cards[at].At);
        }

        foreach (var path in _edges.SelectMany(edge => edge.Paths))
        {
            Canvas.SetLeft(path, -extent.X);
            Canvas.SetTop(path, -extent.Y);
        }
    }

    private void PlaceCard(int index, DiagramPoint at)
    {
        Canvas.SetLeft(_cards[index].View, at.X - _area.X);
        Canvas.SetTop(_cards[index].View, at.Y - _area.Y);
    }

    // The area takes in where the cards are now and keeps all it held, and the scroll moves with its corner, so nothing
    // on screen moves.
    private void GrowArea()
    {
        if (_layout is not { } layout)
        {
            return;
        }

        var shift = layout.GrowExtent();
        var zoom = Scroller.ZoomFactor;
        var horizontal = Scroller.HorizontalOffset + (shift.X * zoom);
        var vertical = Scroller.VerticalOffset + (shift.Y * zoom);
        Place(layout.Extent);
        if (shift.X > 0 || shift.Y > 0)
        {
            Scroller.UpdateLayout();
            Scroller.ChangeView(horizontal, vertical, null, disableAnimation: true);
        }
    }

    // A new diagram opens whole when that is readable, else readable from its top left corner.
    private void OpenAtItsZoom()
    {
        if (!_opening || _layout is not { } layout || Scroller.Visibility != Visibility.Visible)
        {
            return;
        }

        var (width, height) = (Scroller.ViewportWidth, Scroller.ViewportHeight);
        if (width <= 0 || height <= 0)
        {
            return;
        }

        _opening = false;
        var extent = layout.Extent;
        var (opening, whole) = DiagramGeometry.OpeningZoom(extent.Width, extent.Height, width, height);
        var zoom = Math.Max(opening, LowestZoom);
        Scroller.UpdateLayout();
        var horizontal = whole ? Math.Max(0, ((extent.Width * zoom) - width) / 2) : 0;
        var vertical = whole ? Math.Max(0, ((extent.Height * zoom) - height) / 2) : 0;
        Scroller.ChangeView(horizontal, vertical, (float)zoom, disableAnimation: true);
    }

    private void MoveCard(int index, DiagramPoint at)
    {
        if (_layout is not { } layout || index >= _cards.Count)
        {
            return;
        }

        foreach (var routed in layout.MoveCard(index, at))
        {
            if (routed.Relation < _edges.Count)
            {
                Reroute(routed.Relation, _edges[routed.Relation], routed.Edge);
            }
        }

        PlaceCard(index, at);
    }

    // After a move, the area takes in where the card went and the tab keeps every table's place.
    private void SettleMove()
    {
        GrowArea();
        _model.Places = _layout?.KeptPlaces();
    }

    private void Select(int? index)
    {
        if (index is { } wanted && (wanted < 0 || wanted >= _cards.Count))
        {
            index = null;
        }

        if (_selected == index)
        {
            return;
        }

        var previous = _selected;
        _selected = index;
        foreach (var at in _marked)
        {
            _cards[at].Marks.Children.Clear();
        }

        _marked.Clear();
        if (previous is { } before)
        {
            StyleCard(before);
        }

        if (index is { } now && _diagram is { } diagram)
        {
            StyleCard(now);
            _layout?.Raise(now);
            Canvas.SetZIndex(_cards[now].View, ++_topLayer);
            foreach (var key in diagram.KeyRows(now))
            {
                if (key.Table < _cards.Count && key.Row < _cards[key.Table].Shape.Rows)
                {
                    var card = _cards[key.Table];
                    var mark = new XamlRectangle { Width = card.Shape.Width, Height = card.Shape.RowHeight, Fill = _highlightBrush };
                    Canvas.SetTop(mark, card.Shape.HeaderHeight + (card.Shape.RowHeight * key.Row));
                    card.Marks.Children.Add(mark);
                    _marked.Add(key.Table);
                }
            }
        }

        StyleEdges(previous, index);
    }

    private void StyleCard(int index)
    {
        var card = _cards[index];
        var selected = _selected == index;
        card.View.IsSelected = selected;
        card.Header.Background = selected ? _highlightBrush : _headerBrush;
        card.Outline.BorderBrush = selected ? _accentBrush : _borderBrush;
        card.Outline.BorderThickness = new Thickness(selected ? 2 : 1);
    }

    // The selected table's lines go over the others, in the accent.
    private void StyleEdges(int? previous, int? selected)
    {
        if (_diagram is not { } diagram)
        {
            return;
        }

        for (var at = 0; at < _edges.Count && at < diagram.Relations.Count; at++)
        {
            var relation = diagram.Relations[at];
            bool Touches(int? table) => table is { } index && (relation.From == index || relation.To == index);
            if (!Touches(previous) && !Touches(selected))
            {
                continue;
            }

            var on = Touches(selected);
            var visual = _edges[at];
            foreach (var path in visual.Paths)
            {
                path.Stroke = on ? _accentBrush : _lineBrush;
                Canvas.SetZIndex(path, on ? SelectedEdgeLayer : EdgeLayer);
            }

            visual.Line.StrokeThickness = on ? DiagramMarks.SelectedLineWidth : DiagramMarks.LineWidth;
        }
    }

    private string Describe(int index)
    {
        var diagram = _diagram!;
        var table = diagram.Tables[index];
        var neighbours = diagram.Neighbours(index);
        var columns = table.Columns.Select(column => Strings.List(ColumnParts(column)));
        return Strings.Sentences(
            Strings.Plural("DiagramDescribeColumns", table.Columns.Count, table.Columns.Count),
            neighbours.References.Count > 0
                ? Strings.Format("DiagramDescribeReferences", Strings.List(neighbours.References))
                : null,
            neighbours.ReferencedBy.Count > 0
                ? Strings.Format("DiagramDescribeReferencedBy", Strings.List(neighbours.ReferencedBy))
                : null,
            table.Columns.Count > 0
                ? Strings.Format("DiagramDescribeColumnList", string.Join(Strings.Get("DiagramColumnSeparator"), columns))
                : null);
    }

    private static IEnumerable<string> ColumnParts(DiagramColumn column)
    {
        yield return column.Name;
        if (column.TypeName.Length > 0)
        {
            yield return column.TypeName;
        }

        if (column.PrimaryKey)
        {
            yield return Strings.Get("DiagramColumnPrimaryKey");
        }

        if (column.ForeignKey)
        {
            yield return Strings.Get("DiagramColumnForeignKey");
        }

        if (column.Nullable)
        {
            yield return Strings.Get("DiagramColumnOptional");
        }
    }

    private void OpenTable(int index)
    {
        if (_diagram is { } diagram && index < diagram.Tables.Count)
        {
            OpenTableRequested?.Invoke(this, diagram.Tables[index].Table);
        }
    }

    private void ShowStructure(int index)
    {
        if (_diagram is { } diagram && index < diagram.Tables.Count)
        {
            ShowStructureRequested?.Invoke(this, diagram.Tables[index].Table);
        }
    }

    private void AttachSurfaceInput()
    {
        _surface.PointerPressed += OnSurfacePressed;
        _surface.PointerMoved += OnSurfaceMoved;
        _surface.PointerReleased += OnSurfaceReleased;
        _surface.PointerCaptureLost += (_, _) => _pan = null;
    }

    // A press on the empty space clears the selection; the mouse pans from there, and the middle button from anywhere.
    // Touch pans through the ScrollViewer itself.
    private void OnSurfacePressed(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(Scroller);
        if (point.Properties.IsLeftButtonPressed)
        {
            Select(null);
        }
        else if (!point.Properties.IsMiddleButtonPressed)
        {
            return;
        }

        if (e.Pointer.PointerDeviceType != PointerDeviceType.Mouse)
        {
            return;
        }

        _pan = new PanDrag(point.Position, Scroller.HorizontalOffset, Scroller.VerticalOffset);
        _surface.CapturePointer(e.Pointer);
        e.Handled = true;
    }

    private void OnSurfaceMoved(object sender, PointerRoutedEventArgs e)
    {
        if (_pan is not { } pan)
        {
            return;
        }

        var position = e.GetCurrentPoint(Scroller).Position;
        Scroller.ChangeView(
            pan.Horizontal - (position.X - pan.Start.X),
            pan.Vertical - (position.Y - pan.Start.Y),
            null,
            disableAnimation: true);
        e.Handled = true;
    }

    private void OnSurfaceReleased(object sender, PointerRoutedEventArgs e)
    {
        _pan = null;
        _surface.ReleasePointerCaptures();
    }

    // A click puts the keyboard on the card it selects, without scrolling, since the card is under the pointer.
    private void OnCardGotFocus(object sender, RoutedEventArgs e)
    {
        if (sender is not DiagramCardView card)
        {
            return;
        }

        Select(card.Index);
        if (card.FocusState == FocusState.Keyboard)
        {
            card.StartBringIntoView();
        }
    }

    private void OnCardPressed(object sender, PointerRoutedEventArgs e)
    {
        if (sender is not DiagramCardView card || _layout is not { } layout)
        {
            return;
        }

        var point = e.GetCurrentPoint(Scroller);
        if (!point.Properties.IsLeftButtonPressed)
        {
            return;
        }

        card.Focus(FocusState.Pointer);
        Select(card.Index);
        var cards = layout.Cards();
        if (card.Index < cards.Count)
        {
            _drag = new CardDrag(card.Index, point.Position, cards[card.Index].At);
            card.CapturePointer(e.Pointer);
        }

        e.Handled = true;
    }

    private void OnCardMoved(object sender, PointerRoutedEventArgs e)
    {
        if (_drag is not { } drag || sender is not DiagramCardView card || card.Index != drag.Index)
        {
            return;
        }

        var position = e.GetCurrentPoint(Scroller).Position;
        var (dx, dy) = (position.X - drag.Start.X, position.Y - drag.Start.Y);
        if (!drag.Moved && Math.Sqrt((dx * dx) + (dy * dy)) < DragThreshold)
        {
            return;
        }

        drag.Moved = true;
        var zoom = Scroller.ZoomFactor;
        MoveCard(drag.Index, new DiagramPoint(drag.Origin.X + (dx / zoom), drag.Origin.Y + (dy / zoom)));
        e.Handled = true;
    }

    private void OnCardReleased(object sender, PointerRoutedEventArgs e)
    {
        EndDrag();
        (sender as UIElement)?.ReleasePointerCaptures();
    }

    private void OnCardCaptureLost(object sender, PointerRoutedEventArgs e) => EndDrag();

    private void EndDrag()
    {
        var drag = _drag;
        _drag = null;
        if (drag is { Moved: true })
        {
            SettleMove();
        }
    }

    private void OnCardDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (sender is DiagramCardView card)
        {
            OpenTable(card.Index);
            e.Handled = true;
        }
    }

    private void OnCardContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (sender is not DiagramCardView card)
        {
            return;
        }

        args.Handled = true;
        card.Focus(FocusState.Programmatic);
        Select(card.Index);
        var index = card.Index;
        var menu = new MenuFlyout();
        menu.Items.Add(MenuItem("DiagramMenuOpenTable", Symbol.OpenFile, () => OpenTable(index)));
        menu.Items.Add(MenuItem("ObjectMenuShowStructure", Symbol.List, () => ShowStructure(index)));
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(MenuItem("ObjectMenuCopyName", Symbol.Copy, () =>
        {
            if (_diagram is { } diagram && index < diagram.Tables.Count)
            {
                AppClipboard.Copy(diagram.Tables[index].Table.Name, card);
            }
        }));
        if (args.TryGetPosition(card, out var point))
        {
            menu.ShowAt(card, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(card);
        }
    }

    private static MenuFlyoutItem MenuItem(string text, Symbol icon, Action invoke)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get(text), Icon = new SymbolIcon(icon) };
        item.Click += (_, _) => invoke();
        return item;
    }

    // Enter opens the table, the arrows move to the card that way, and Alt with an arrow moves the table.
    private void OnCardKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (sender is not DiagramCardView card)
        {
            return;
        }

        if (e.Key == VirtualKey.Enter)
        {
            OpenTable(card.Index);
            e.Handled = true;
            return;
        }

        FocusNavigationDirection? toward = e.Key switch
        {
            VirtualKey.Left => FocusNavigationDirection.Left,
            VirtualKey.Right => FocusNavigationDirection.Right,
            VirtualKey.Up => FocusNavigationDirection.Up,
            VirtualKey.Down => FocusNavigationDirection.Down,
            _ => null,
        };
        if (toward is not { } direction)
        {
            return;
        }

        if (e.KeyStatus.IsMenuKeyDown)
        {
            var (dx, dy) = direction switch
            {
                FocusNavigationDirection.Left => (-MoveStep, 0.0),
                FocusNavigationDirection.Right => (MoveStep, 0.0),
                FocusNavigationDirection.Up => (0.0, -MoveStep),
                _ => (0.0, MoveStep),
            };
            MoveBy(card.Index, dx, dy);
            card.StartBringIntoView();
        }
        else
        {
            FocusManager.TryMoveFocus(direction, new FindNextElementOptions { SearchRoot = _surface });
        }

        e.Handled = true;
    }

    private void MoveBy(int index, double dx, double dy)
    {
        if (_layout is not { } layout || layout.Cards() is not { } cards || index >= cards.Count)
        {
            return;
        }

        var from = cards[index].At;
        MoveCard(index, new DiagramPoint(from.X + dx, from.Y + dy));
        SettleMove();
    }

    private void OnViewChanged(object? sender, ScrollViewerViewChangedEventArgs e)
    {
        if (e.IsIntermediate)
        {
            return;
        }

        ShowZoom();
        var detail = Scroller.ZoomFactor >= DiagramGeometry.DetailZoom;
        if (detail == _detail)
        {
            return;
        }

        _detail = detail;
        foreach (var card in _cards)
        {
            card.Rows.Visibility = detail ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    // Zoom in and out keep the middle of the view where it is.
    private void SetZoom(double zoom)
    {
        zoom = Math.Clamp(zoom, LowestZoom, DiagramGeometry.MaxZoom);
        var (width, height) = (Scroller.ViewportWidth, Scroller.ViewportHeight);
        var old = Scroller.ZoomFactor;
        var middleX = (Scroller.HorizontalOffset + (width / 2)) / old;
        var middleY = (Scroller.VerticalOffset + (height / 2)) / old;
        Scroller.ChangeView((middleX * zoom) - (width / 2), (middleY * zoom) - (height / 2), (float)zoom, disableAnimation: true);
    }

    // What the cards and lines cover now, whole and in the middle of the view; not past 100%.
    private void Fit()
    {
        if (_layout is not { } layout)
        {
            return;
        }

        var bounds = layout.Bounds;
        var (width, height) = (Scroller.ViewportWidth, Scroller.ViewportHeight);
        var zoom = Math.Max(LowestZoom, DiagramGeometry.FitZoom(bounds.Width, bounds.Height, width, height));
        var middleX = bounds.X - _area.X + (bounds.Width / 2);
        var middleY = bounds.Y - _area.Y + (bounds.Height / 2);
        Scroller.ChangeView((middleX * zoom) - (width / 2), (middleY * zoom) - (height / 2), (float)zoom, disableAnimation: true);
    }

    private void OnZoomIn(object sender, RoutedEventArgs e) => SetZoom(DiagramGeometry.ZoomIn(Scroller.ZoomFactor));

    private void OnZoomOut(object sender, RoutedEventArgs e) =>
        SetZoom(Math.Max(LowestZoom, DiagramGeometry.ZoomOut(Scroller.ZoomFactor)));

    private void OnZoomReset(object sender, RoutedEventArgs e) => SetZoom(1);

    private void OnZoomFit(object sender, RoutedEventArgs e) => Fit();

    // Every table back where the automatic layout places it, then the whole of it in view.
    private void OnResetLayout(object sender, RoutedEventArgs e)
    {
        if (_layout is not { } layout)
        {
            return;
        }

        layout.Arrange();
        var edges = layout.Edges();
        for (var at = 0; at < _edges.Count && at < edges.Count; at++)
        {
            Reroute(at, _edges[at], edges[at]);
        }

        Place(layout.Extent);
        _model.Places = null;
        Scroller.UpdateLayout();
        Fit();
        if (_selected is { } selected)
        {
            _cards[selected].View.StartBringIntoView();
        }
    }

    private static PathGeometry LineGeometry(DiagramEdge edge)
    {
        var figure = new PathFigure { StartPoint = At(edge.Start), IsFilled = false, IsClosed = false };
        figure.Segments.Add(new LineSegment { Point = At(edge.StartStub) });
        figure.Segments.Add(new BezierSegment
        {
            Point1 = At(edge.ControlStart),
            Point2 = At(edge.ControlEnd),
            Point3 = At(edge.EndStub),
        });
        figure.Segments.Add(new LineSegment { Point = At(edge.End) });
        var geometry = new PathGeometry();
        geometry.Figures.Add(figure);
        return geometry;
    }

    private static PathGeometry MarksGeometry(DiagramMarks marks)
    {
        var geometry = new PathGeometry();
        foreach (var (from, to) in marks.Lines)
        {
            var figure = new PathFigure { StartPoint = At(from), IsFilled = false, IsClosed = false };
            figure.Segments.Add(new LineSegment { Point = At(to) });
            geometry.Figures.Add(figure);
        }

        return geometry;
    }

    private static GeometryGroup CirclesGeometry(DiagramMarks marks)
    {
        var group = new GeometryGroup();
        foreach (var circle in marks.Circles)
        {
            group.Children.Add(new EllipseGeometry
            {
                Center = At(circle),
                RadiusX = DiagramMarks.CircleRadius,
                RadiusY = DiagramMarks.CircleRadius,
            });
        }

        return group;
    }

    private static Point At(DiagramPoint point) => new(point.X, point.Y);

    private sealed record CardParts(Canvas Root, Border Header, Border Outline, Canvas Rows, Canvas Marks);

    private sealed record CardVisual(DiagramCardView View, Border Header, Border Outline, Canvas Rows, Canvas Marks, DiagramCardShape Shape);

    private sealed record EdgeVisual(XamlPath Line, XamlPath Marks, XamlPath Circles)
    {
        public IEnumerable<XamlPath> Paths => [Line, Marks, Circles];
    }

    private sealed record PanDrag(Point Start, double Horizontal, double Vertical);

    private sealed class CardDrag(int index, Point start, DiagramPoint origin)
    {
        public int Index { get; } = index;

        public Point Start { get; } = start;

        public DiagramPoint Origin { get; } = origin;

        public bool Moved { get; set; }
    }
}
