using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.DataGrid.Model;
using TablePro.Graphics.Input;
using Windows.System;

namespace TablePro.DataGrid;

// Shift and the wheel scroll sideways.
public sealed partial class DataGridView
{
    // The grid moves a turn frame by frame, because ScrollViewer.ChangeView jumps even when asked to animate.
    private sealed record Glide(double From, double To, long Started);

    private Glide? _glide;

    internal bool IsGliding => _glide is not null;

    // The root of the ScrollViewer's template, once there is one to take the wheel.
    internal UIElement? WheelRoot { get; private set; }

    // Sized rather than Loaded: a grid that starts collapsed, as a results pane's does, loads with no template yet.
    private void InitializeWheel() => _scroller.SizeChanged += (_, _) => TakeTheWheel();

    // The template's root, not the ScrollViewer: a turn reaches it before the ScrollViewer scrolls down by it, from
    // every part of the grid, the empty space under the last row too.
    private void TakeTheWheel()
    {
        if (WheelRoot is not null
            || VisualTreeHelper.GetChildrenCount(_scroller) == 0
            || VisualTreeHelper.GetChild(_scroller, 0) is not UIElement root)
        {
            return;
        }
        WheelRoot = root;
        root.PointerWheelChanged += OnWheel;
        // A press takes hold of the grid, on a scroll bar's thumb too, which marks it handled.
        root.AddHandler(PointerPressedEvent, new PointerEventHandler((_, _) => StopGlide()), handledEventsToo: true);
    }

    // Every other turn is the ScrollViewer's: down, with another key held, or sideways by the wheel or touchpad itself.
    private void OnWheel(object sender, PointerRoutedEventArgs e)
    {
        var properties = e.GetCurrentPoint(this).Properties;
        // Pointer modifiers missed a Shift sent by SendInput on the runners; the thread's key state has it.
        var shift = e.KeyModifiers.HasFlag(VirtualKeyModifiers.Shift) || IsDown(VirtualKey.Shift);
        var other = (e.KeyModifiers & ~VirtualKeyModifiers.Shift) != 0
            || IsDown(VirtualKey.Control) || IsDown(VirtualKey.Menu);
        if (!shift || other || properties.IsHorizontalMouseWheel)
        {
            StopGlide();
            return;
        }
        ScrollSideways(properties.MouseWheelDelta);
        e.Handled = true;
    }

    internal void ScrollSideways(int wheelDelta)
    {
        var turn = GridWheel.Sideways(wheelDelta, Wheel.LinesPerNotch(), _rowHeight, VisibleArea().Width);
        // Turns add up: the next one goes on from where the last was going.
        var to = Math.Clamp((_glide?.To ?? _viewX) + turn, 0, Math.Max(0, _scroller.ScrollableWidth));
        if (to == _viewX)
        {
            StopGlide();
            return;
        }
        if (_glide is null)
        {
            CompositionTarget.Rendering += OnGlideFrame;
        }
        // With Windows' animation effects off too, as the ScrollViewer's own turn downward glides then.
        _glide = new Glide(_viewX, to, Stopwatch.GetTimestamp());
    }

    private void OnGlideFrame(object? sender, object e)
    {
        if (_glide is not { } glide)
        {
            return;
        }
        var elapsed = Stopwatch.GetElapsedTime(glide.Started);
        MoveView(GridWheel.Position(glide.From, glide.To, elapsed), _viewY);
        if (elapsed >= GridWheel.GlideTime)
        {
            StopGlide();
        }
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
}
