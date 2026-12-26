using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.DataGrid.Model;
using TerraFX.Interop.Windows;
using Windows.System;
using static TerraFX.Interop.Windows.Windows;

namespace TablePro.DataGrid;

public sealed partial class DataGridView
{
    // A sideways turn on its way. ScrollViewer.ChangeView jumps even when asked to animate, so the grid moves it
    // frame by frame.
    private sealed record Glide(double From, double To, long Started, int Scrolls, IGridData? Data);

    private Glide? _glide;

    // Counts every ScrollTo, so a glide can tell that something else moved the grid and leave it there.
    private int _scrolls;

    internal bool IsGliding => _glide is not null;

    // The root of the ScrollViewer's template, once there is one to take the wheel.
    internal UIElement? WheelRoot { get; private set; }

    private void InitializeWheel()
    {
        // Sized rather than Loaded: a grid that starts collapsed, as a results pane's does, loads with no template yet.
        _scroller.SizeChanged += (_, _) => TakeTheWheel();
        Unloaded += (_, _) => StopGlide();
    }

    // The template's root, not the ScrollViewer: a turn reaches it before the ScrollViewer scrolls down by it, from
    // every part of the grid, the empty space under the last row too.
    private void TakeTheWheel()
    {
        if (WheelRoot is null
            && VisualTreeHelper.GetChildrenCount(_scroller) > 0
            && VisualTreeHelper.GetChild(_scroller, 0) is UIElement root)
        {
            WheelRoot = root;
            root.PointerWheelChanged += OnWheel;
            // A press takes hold of the grid, a scrollbar's thumb included, which the scroll bar marks handled.
            root.AddHandler(PointerPressedEvent, new PointerEventHandler((_, _) => StopGlide()), handledEventsToo: true);
        }
    }

    // Every other turn is the ScrollViewer's: down, zoom keys held, and a wheel or touchpad that turns sideways itself.
    private void OnWheel(object sender, PointerRoutedEventArgs e)
    {
        var properties = e.GetCurrentPoint(this).Properties;
        if (e.KeyModifiers != VirtualKeyModifiers.Shift || properties.IsHorizontalMouseWheel)
        {
            StopGlide();
            return;
        }
        ScrollSideways(properties.MouseWheelDelta);
        e.Handled = true;
    }

    internal void ScrollSideways(int wheelDelta)
    {
        var running = _glide is { } glide && glide.Scrolls == _scrolls ? glide : null;
        // Turns add up: the next one goes on from where the last was going.
        var to = Math.Clamp(
            (running?.To ?? _viewX) + GridWheel.Sideways(wheelDelta, WheelLines(), _rowHeight, VisibleArea().Width),
            0,
            Math.Max(0, _scroller.ScrollableWidth));
        // With Windows' animation effects off too, as the ScrollViewer's turn downward still glides then.
        if (_glide is null)
        {
            CompositionTarget.Rendering += OnGlideFrame;
        }
        _glide = new Glide(_viewX, to, Stopwatch.GetTimestamp(), _scrolls, _data);
    }

    private void OnGlideFrame(object? sender, object e)
    {
        if (_glide is not { } glide || glide.Scrolls != _scrolls || !ReferenceEquals(glide.Data, _data))
        {
            StopGlide();
            return;
        }
        var elapsed = Stopwatch.GetElapsedTime(glide.Started);
        ScrollTo(GridWheel.Position(glide.From, glide.To, elapsed), _viewY);
        if (elapsed >= GridWheel.Glide)
        {
            StopGlide();
            return;
        }
        _glide = glide with { Scrolls = _scrolls };
    }

    private void StopGlide()
    {
        if (_glide is null)
        {
            return;
        }
        _glide = null;
        CompositionTarget.Rendering -= OnGlideFrame;
    }

    private static unsafe uint WheelLines()
    {
        uint lines = 3;
        return SystemParametersInfoW(SPI.SPI_GETWHEELSCROLLLINES, 0, &lines, 0) ? lines : 3;
    }
}
