using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.Graphics;
using TablePro.Interop;
using TablePro.Terminal.Model;
using Windows.Foundation;
using Windows.System;
using static TerraFX.Interop.Windows.SM;
using static TerraFX.Interop.Windows.Windows;

namespace TablePro.Terminal;

// A program that tracks the mouse gets it, unless Shift is held; otherwise a drag selects, a double click a word, a
// triple click a line, the wheel scrolls the history, and Ctrl+click opens a link.
public sealed partial class TerminalControl
{
    private const int WheelNotch = 120;
    private const int VkMenu = 0x12;

    // Where the pointer of a selection drag under way is; the core holds the drag's first cell in its buffer.
    private Point? _dragPointer;
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? _dragScroll;
    private TerminalMouseButton? _held;
    private ulong _lastClickTime;
    private Point _lastClickPoint;
    private int _clickCount;
    private int _wheel;
    private int _tilt;
    private uint _hoverLink;
    private string? _menuLink;
    private Point _lastPointer;
    private bool _pointerInside;

    private void HookPointer()
    {
        PointerPressed += OnPointerPressed;
        PointerMoved += OnPointerMoved;
        PointerReleased += OnPointerReleased;
        PointerCaptureLost += (_, _) => LoseCapture();
        PointerExited += (_, _) =>
        {
            _pointerInside = false;
            SetHoverLink(0);
        };
        PointerWheelChanged += OnPointerWheelChanged;
        ContextRequested += OnContextRequested;
        ContextFlyout = BuildContextMenu();
    }

    private void OnPointerPressed(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(_panel);
        _lastPointer = point.Position;
        var shift = (e.KeyModifiers & VirtualKeyModifiers.Shift) != 0;
        Focus(FocusState.Pointer);
        if (_session is not { } session || !InView(point.Position))
        {
            return;
        }

        if (session.MouseTracking && !shift && ButtonOf(point.Properties) is { } button)
        {
            _held = button;
            SendMouse(TerminalMouseAction.Press, button, point.Position, e.KeyModifiers);
            CapturePointer(e.Pointer);
            e.Handled = true;
            return;
        }

        if (!point.Properties.IsLeftButtonPressed)
        {
            return;
        }

        var cell = CellAt(point.Position);
        if ((e.KeyModifiers & VirtualKeyModifiers.Control) != 0 && LinkUnder(cell) is { } link)
        {
            OpenLink(link);
            e.Handled = true;
            return;
        }

        CountClick(point.Timestamp, point.Position);
        CapturePointer(e.Pointer);
        e.Handled = true;
        EndSelectionDrag();
        try
        {
            switch (_clickCount)
            {
                case 2:
                    session.SelectWord(cell);
                    break;
                case 3:
                    session.SelectLine(cell);
                    break;
                default:
                    session.BeginSelection(cell);
                    _dragPointer = point.Position;
                    break;
            }
        }
        catch (TableProException)
        {
            // A point the screen no longer has, after a resize the frame did not show yet: a drag that cannot start
            // leaves no selection from before it.
            if (_clickCount is not (2 or 3))
            {
                session.ClearSelection();
            }
        }

        Invalidate();
    }

    private void OnPointerMoved(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(_panel);
        _lastPointer = point.Position;
        _pointerInside = true;
        if (_session is not { } session)
        {
            return;
        }

        var shift = (e.KeyModifiers & VirtualKeyModifiers.Shift) != 0;
        switch (TerminalPointerMoves.Route(_dragPointer is not null, _held is not null, session.MouseTracking, shift))
        {
            case TerminalPointerMove.Drag when point.Properties.IsLeftButtonPressed:
                _dragPointer = point.Position;
                ExtendSelectionDrag();
                FollowDragPastEdges();
                break;
            case TerminalPointerMove.Drag:
                // The release went elsewhere.
                EndSelectionDrag();
                break;
            case TerminalPointerMove.Program:
                SendMouse(TerminalMouseAction.Motion, _held, point.Position, e.KeyModifiers);
                break;
            default:
                SetHoverLink(LinkIdAt(CellAt(point.Position)));
                break;
        }
    }

    private void OnPointerReleased(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(_panel);
        if (_held is { } button)
        {
            _held = null;
            SendMouse(TerminalMouseAction.Release, button, point.Position, e.KeyModifiers);
        }

        EndSelectionDrag();
        ReleasePointerCapture(e.Pointer);
    }

    private void OnPointerWheelChanged(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(_panel);
        var delta = point.Properties.MouseWheelDelta;
        if (_session is not { } session || delta == 0)
        {
            return;
        }

        // A tilt wheel or a sideways swipe reaches only a program that tracks the mouse, as buttons six and seven.
        if (point.Properties.IsHorizontalMouseWheel)
        {
            _tilt += delta;
            var steps = _tilt / WheelNotch;
            _tilt %= WheelNotch;
            if (steps != 0 && session.MouseTracking && (e.KeyModifiers & VirtualKeyModifiers.Shift) == 0)
            {
                var side = steps > 0 ? TerminalMouseButton.Seven : TerminalMouseButton.Six;
                for (var step = 0; step < Math.Min(Math.Abs(steps), 10); step++)
                {
                    SendMouse(TerminalMouseAction.Press, side, point.Position, e.KeyModifiers);
                }

                e.Handled = true;
            }

            return;
        }

        // A fine wheel or a touchpad sends parts of a notch; they add up, and only whole notches scroll.
        _wheel += delta;
        var notches = _wheel / WheelNotch;
        _wheel %= WheelNotch;
        e.Handled = true;
        if (notches == 0)
        {
            return;
        }

        if (session.MouseTracking && (e.KeyModifiers & VirtualKeyModifiers.Shift) == 0)
        {
            var button = notches > 0 ? TerminalMouseButton.Four : TerminalMouseButton.Five;
            for (var notch = 0; notch < Math.Min(Math.Abs(notches), 10); notch++)
            {
                SendMouse(TerminalMouseAction.Press, button, point.Position, e.KeyModifiers);
            }
        }
        else if (WheelLines() is var lines and > 0)
        {
            Scroll(new TerminalScroll.Delta(-notches * lines));
            ExtendSelectionDrag();
        }
    }

    // From the drag's first cell, wherever the scroll took it, to the cell under the pointer, held to the grid.
    private void ExtendSelectionDrag()
    {
        if (_dragPointer is not { } pointer || _session is not { } session)
        {
            return;
        }

        try
        {
            if (!session.ExtendSelection(CellAt(pointer), rectangle: (GetKeyState(VkMenu) & 0x8000) != 0))
            {
                // The core cleared the selection: its first cell left the scrollback, or the program changed screens.
                EndSelectionDrag();
            }
        }
        catch (TableProException)
        {
            // A cell a resize took before the frame showed it; the drag goes on from the next move.
        }

        Invalidate();
    }

    private int DragAutoscrollRows => _dragPointer is { } pointer && _renderer is { } renderer && Rows > 0
        ? TerminalDragAutoscroll.Rows(
            pointer.Y * renderer.Scale, renderer.Grid.Top(0), renderer.Grid.Top(Rows), renderer.Grid.CellHeight)
        : 0;

    // A timer scrolls the history while the pointer stays past an edge, moved or not.
    private void FollowDragPastEdges()
    {
        if (DragAutoscrollRows == 0)
        {
            StopDragAutoscroll();
            return;
        }

        if (_dragScroll is not null)
        {
            return;
        }

        _dragScroll = _dispatcher.CreateTimer();
        _dragScroll.Interval = TerminalDragAutoscroll.Interval;
        _dragScroll.IsRepeating = true;
        _dragScroll.Tick += (_, _) => AutoscrollTick();
        _dragScroll.Start();
    }

    // The drag is checked before the scroll, so one a program's screen change ended moves no screen. Output can still
    // change screens between the two calls, a window of a moment that is kept.
    private void AutoscrollTick()
    {
        var rows = DragAutoscrollRows;
        if (rows == 0 || _session is null)
        {
            StopDragAutoscroll();
            return;
        }

        ExtendSelectionDrag();
        if (_dragPointer is null)
        {
            return;
        }

        Scroll(new TerminalScroll.Delta(rows));
        ExtendSelectionDrag();
    }

    private void StopDragAutoscroll()
    {
        _dragScroll?.Stop();
        _dragScroll = null;
    }

    // The selection stays as the drag left it, unless output trimmed its first cell since the pointer last moved.
    private void EndSelectionDrag()
    {
        StopDragAutoscroll();
        if (_dragPointer is null)
        {
            return;
        }

        _dragPointer = null;
        if (_session is { } session && !session.EndSelection())
        {
            Invalidate();
        }
    }

    // A button the program heard pressed is released for it, so it never waits for one the window took away.
    private void LoseCapture()
    {
        EndSelectionDrag();
        if (_held is { } button)
        {
            _held = null;
            SendMouse(TerminalMouseAction.Release, button, _lastPointer, VirtualKeyModifiers.None);
        }
    }

    // A program that tracks the mouse takes the right button too; Shift brings the menu back.
    private void OnContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        var shift = (GetKeyState(0x10) & 0x8000) != 0;
        if (_session is { MouseTracking: true } && !shift && args.TryGetPosition(this, out _))
        {
            args.Handled = true;
            return;
        }

        // The URI as the clicked frame names it; the next frame can give its id to another link.
        _menuLink = args.TryGetPosition(_panel, out var position) && LinkIdAt(CellAt(position)) is var id and not 0
            ? _view?.LinkUri(id)
            : null;
        UpdateMenu();
    }

    private MenuFlyout BuildContextMenu()
    {
        var menu = new MenuFlyout();
        MenuFlyoutItem Add(string name, string automationId, Action action)
        {
            var item = new MenuFlyoutItem { Text = HostStrings.Get(name), Tag = automationId };
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(item, automationId);
            item.Click += (_, _) => action();
            menu.Items.Add(item);
            return item;
        }

        Add("TerminalMenuOpenLink", "TerminalOpenLink", () =>
        {
            if (OpenableLink(_menuLink) is { } link)
            {
                OpenLink(link);
            }
        });
        Add("TerminalMenuCopyLink", "TerminalCopyLink", () =>
        {
            if (_menuLink is { } uri)
            {
                ClipboardText.TrySet(uri);
            }
        });
        menu.Items.Add(new MenuFlyoutSeparator { Tag = "TerminalLinkSeparator" });
        Add("TerminalMenuCopy", "TerminalCopy", () => Copy()).KeyboardAcceleratorTextOverride = HostStrings.Get("TerminalKeyCopy");
        Add("TerminalMenuPaste", "TerminalPaste", () => _ = PasteAsync()).KeyboardAcceleratorTextOverride =
            HostStrings.Get("TerminalKeyPaste");
        Add("TerminalMenuSelectAll", "TerminalSelectAll", SelectAll).KeyboardAcceleratorTextOverride =
            HostStrings.Get("TerminalKeySelectAll");
        menu.Items.Add(new MenuFlyoutSeparator { Tag = "TerminalPromptSeparator" });
        Add("TerminalMenuSelectOutput", "TerminalSelectOutput", SelectLastOutput);
        Add("TerminalMenuPreviousPrompt", "TerminalPreviousPrompt", () => JumpToPrompt(-1)).KeyboardAcceleratorTextOverride =
            HostStrings.Get("TerminalKeyPreviousPrompt");
        Add("TerminalMenuNextPrompt", "TerminalNextPrompt", () => JumpToPrompt(1)).KeyboardAcceleratorTextOverride =
            HostStrings.Get("TerminalKeyNextPrompt");
        menu.Items.Add(new MenuFlyoutSeparator());
        Add("TerminalMenuFind", "TerminalFind", () => FindRequested?.Invoke(this, EventArgs.Empty)).KeyboardAcceleratorTextOverride =
            HostStrings.Get("TerminalKeyFind");
        Add("TerminalMenuClear", "TerminalClear", ClearScreen);
        return menu;
    }

    private void UpdateMenu()
    {
        if (ContextFlyout is not MenuFlyout menu)
        {
            return;
        }

        var link = _menuLink is not null;
        var prompts = HasPromptMarks;
        foreach (var item in menu.Items)
        {
            switch (item.Tag as string)
            {
                case "TerminalOpenLink":
                    item.Visibility = OpenableLink(_menuLink) is not null ? Visibility.Visible : Visibility.Collapsed;
                    break;
                case "TerminalCopyLink":
                case "TerminalLinkSeparator":
                    item.Visibility = link ? Visibility.Visible : Visibility.Collapsed;
                    break;
                case "TerminalPromptSeparator":
                case "TerminalSelectOutput":
                case "TerminalPreviousPrompt":
                case "TerminalNextPrompt":
                    item.Visibility = prompts ? Visibility.Visible : Visibility.Collapsed;
                    break;
                case "TerminalCopy":
                    ((MenuFlyoutItem)item).IsEnabled = HasSelection;
                    break;
                default:
                    break;
            }
        }
    }

    private void SendMouse(TerminalMouseAction action, TerminalMouseButton? button, Point position, VirtualKeyModifiers keys)
    {
        if (_session is not { } session || _renderer is not { } renderer)
        {
            return;
        }

        var scale = renderer.Scale;
        var surface = new TerminalSurface(
            PixelWidth(), PixelHeight(), renderer.Grid.CellWidth, renderer.Grid.CellHeight,
            renderer.Grid.PaddingY, renderer.Grid.PaddingY, renderer.Grid.PaddingX, renderer.Grid.PaddingX);
        var modifiers = (ushort)(((keys & VirtualKeyModifiers.Shift) != 0 ? 1 : 0)
            | ((keys & VirtualKeyModifiers.Control) != 0 ? 2 : 0)
            | ((keys & VirtualKeyModifiers.Menu) != 0 ? 4 : 0));
        session.SendMouse(
            new TerminalMouse(action, button, modifiers, (float)(position.X * scale), (float)(position.Y * scale)),
            surface);
    }

    private TerminalCell CellAt(Point position)
    {
        if (_renderer is not { } renderer)
        {
            return new TerminalCell(0, 0);
        }

        var (x, y) = renderer.Grid.CellAt(position.X * renderer.Scale, position.Y * renderer.Scale, Columns, Rows);
        return new TerminalCell(x, y);
    }

    // UI Automation's Select: the cells from the start's to the last character's, or no selection for an empty range.
    internal void SelectText(int start, int end)
    {
        if (_session is not { } session || _view is not { } view)
        {
            return;
        }

        try
        {
            if (end <= start || view.CellOfOffset(start) is not { } first
                || view.CellOfOffset(TerminalTextUnits.PreviousCharacter(view.Text, end)) is not { } last)
            {
                session.ClearSelection();
            }
            else
            {
                session.Select(
                    new TerminalCell(first.X, first.Y),
                    new TerminalCell(last.X + Math.Max(1, last.Width) - 1, last.Y),
                    rectangle: false);
            }
        }
        catch (TableProException)
        {
            // A cell the screen no longer has; the next frame's text holds another range.
        }

        Invalidate();
    }

    // The text model's offset of the cell under a point, for UI Automation.
    internal int? OffsetAt(Point position) => _view is { } view ? CellOffset(view, CellAt(position)) : null;

    private static int? CellOffset(TerminalView view, TerminalCell cell) => view.OffsetOfCell(cell.X, cell.Y);

    private uint LinkIdAt(TerminalCell cell)
    {
        var index = cell.Y * Columns + cell.X;
        return (uint)index < (uint)_links.Length ? _links[index] : 0;
    }

    private Uri? LinkUnder(TerminalCell cell) => LinkUri(LinkIdAt(cell));

    private Uri? LinkUri(uint id) => id == 0 ? null : OpenableLink(_view?.LinkUri(id));

    // Only a link a browser or a mail app opens: http, https and mailto. Any other scheme can only be copied.
    private static Uri? OpenableLink(string? text) =>
        text is not null && Uri.TryCreate(text, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https" or "mailto"
            ? uri
            : null;

    private void OpenLink(Uri link) => LinkOpened?.Invoke(this, link);

    private void SetHoverLink(uint link)
    {
        if (_hoverLink == link)
        {
            return;
        }

        ShowHover(link);
        Invalidate();
    }

    // From the frame just fetched, with no redraw of its own: the frame being drawn shows it.
    private void HoverAtPointer()
    {
        var link = _pointerInside && _held is null && _dragPointer is null ? LinkIdAt(CellAt(_lastPointer)) : 0;
        if (link != _hoverLink || link != 0)
        {
            ShowHover(link);
        }
    }

    private void ShowHover(uint link)
    {
        _hoverLink = link;
        ProtectedCursor = link != 0 && LinkUri(link) is not null ? InputSystemCursor.Create(InputSystemCursorShape.Hand) : null;
    }

    private bool InView(Point position) => position.X < _panel.ActualWidth && position.Y < _panel.ActualHeight;

    private static TerminalMouseButton? ButtonOf(PointerPointProperties properties) =>
        properties.IsLeftButtonPressed ? TerminalMouseButton.Left
        : properties.IsRightButtonPressed ? TerminalMouseButton.Right
        : properties.IsMiddleButtonPressed ? TerminalMouseButton.Middle
        : null;

    private void CountClick(ulong timestamp, Point position)
    {
        var interval = GetDoubleClickTime() * 1000UL;
        var slopX = GetSystemMetrics(SM_CXDOUBLECLK) / 2.0;
        var slopY = GetSystemMetrics(SM_CYDOUBLECLK) / 2.0;
        var near = Math.Abs(position.X - _lastClickPoint.X) <= slopX && Math.Abs(position.Y - _lastClickPoint.Y) <= slopY;
        _clickCount = timestamp - _lastClickTime <= interval && near ? _clickCount % 3 + 1 : 1;
        _lastClickTime = timestamp;
        _lastClickPoint = position;
    }

    // The system's wheel setting: lines a notch, none when the user turned wheel scrolling off, or a screen at a time.
    private unsafe int WheelLines()
    {
        const uint PageAtATime = uint.MaxValue;
        uint lines = 3;
        if (!SystemParametersInfoW(TerraFX.Interop.Windows.SPI.SPI_GETWHEELSCROLLLINES, 0, &lines, 0))
        {
            return 3;
        }

        return lines == PageAtATime ? Math.Max(1, Rows - 1) : (int)Math.Min(lines, 100);
    }
}
