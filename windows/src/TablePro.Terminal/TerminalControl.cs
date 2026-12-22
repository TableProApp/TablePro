using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using TablePro.Editor.Model;
using TablePro.Graphics;
using TablePro.Graphics.Input;
using TablePro.Interop;
using TablePro.Terminal.Automation;
using TablePro.Terminal.Model;

namespace TablePro.Terminal;

// A terminal session drawn with Direct2D in a SwapChainPanel on the editor's per-thread device (core render.md 4.2).
// One frame per Redraw, fetched from the session's one view, paced by the swap chain's frame latency waitable.
public sealed partial class TerminalControl : UserControl, IDisposable
{
    private const float DefaultFontSize = 13;

    private readonly Grid _root = new();
    private readonly SwapChainPanel _panel = new();
    private readonly ScrollBar _scrollBar = new()
    {
        Orientation = Orientation.Vertical,
        IndicatorMode = ScrollingIndicatorMode.MouseIndicator,
        SmallChange = 1,
    };

    private readonly DispatcherQueue _dispatcher;
    private readonly Windows.UI.ViewManagement.UISettings _uiSettings = new();
    private TerminalSession? _session;
    private TerminalView? _view;
    private GraphicsDevice? _device;
    private TerminalRenderer? _renderer;
    private TsfInput? _tsf;
    private TerminalAutomationPeer? _peer;
    private TerminalPalette? _palette;
    private Microsoft.UI.Input.InputActivationListener? _activation;
    private bool _windowActive = true;
    private bool _reportedFocus;
    private string _lastText = string.Empty;
    private (int, int)? _lastSelection;
    private uint[] _links = [];
    private int _drainQueued;
    private bool _renderQueued;
    private bool _waitingForTick;
    private bool _loaded;
    private bool _disposed;
    private bool _settingScroll;
    private bool _focused;
    private float _fontSize = DefaultFontSize;
    private string? _fontFamily;
    private string? _lightScheme;
    private string? _darkScheme;

    public TerminalControl()
    {
        _dispatcher = DispatcherQueue.GetForCurrentThread();
        IsTabStop = true;
        UseSystemFocusVisuals = false;
        Background = new SolidColorBrush(Colors.Transparent);
        _root.Background = new SolidColorBrush(Colors.Transparent);
        _root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        _root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        _root.Children.Add(_panel);
        Grid.SetColumn(_scrollBar, 1);
        _root.Children.Add(_scrollBar);
        Content = _root;

        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
        _panel.SizeChanged += (_, _) => OnViewResized();
        _panel.CompositionScaleChanged += (_, _) => OnScaleChanged();
        _scrollBar.ValueChanged += OnScrollBarChanged;
        ActualThemeChanged += (_, _) => ApplyColors();
        GotFocus += (_, _) => OnFocusChanged(true);
        LostFocus += (_, _) => OnFocusChanged(false);
        CharacterReceived += OnCharacterReceived;
        HookPointer();
    }

    // Title, working directory, bell, notification and exit, in order, on the UI thread; Redraw and a clipboard write stay
    // the control's own.
    public event EventHandler<TerminalEvent>? EventReceived;

    // Ctrl+Shift+F or the context menu's Find; the host shows its find bar.
    public event EventHandler? FindRequested;

    // A link the user opened, an http, https or mailto URI; the host opens it.
    public event EventHandler<Uri>? LinkOpened;

    // A paste the core refused for a reason the user cannot answer here, such as its length.
    public event EventHandler<CoreError>? PasteRefused;

    // Asked before a paste the core called unsafe, such as text with a line break for a program without bracketed
    // paste; true sends it.
    public Func<string, Task<bool>>? ConfirmUnsafePaste { get; set; }

    // Null, or a family that is not installed, draws with Cascadia Mono, Consolas or Courier New.
    public string? TerminalFontFamily
    {
        get => _fontFamily;
        set
        {
            var family = string.IsNullOrWhiteSpace(value) ? null : value;
            if (!string.Equals(family, _fontFamily, StringComparison.Ordinal))
            {
                _fontFamily = family;
                ConfigureFont();
            }
        }
    }

    public float TerminalFontSize
    {
        get => _fontSize;
        set
        {
            var size = Math.Clamp(value, 6, 72);
            if (Math.Abs(size - _fontSize) > 0.001)
            {
                _fontSize = size;
                ConfigureFont();
            }
        }
    }

    // The editor's scheme for each appearance, so the terminal has the colors of the SQL beside it.
    public string? LightColorScheme
    {
        get => _lightScheme;
        set
        {
            if (!string.Equals(_lightScheme, value, StringComparison.Ordinal))
            {
                _lightScheme = value;
                ApplyColors();
            }
        }
    }

    public string? DarkColorScheme
    {
        get => _darkScheme;
        set
        {
            if (!string.Equals(_darkScheme, value, StringComparison.Ordinal))
            {
                _darkScheme = value;
                ApplyColors();
            }
        }
    }

    public TerminalSession? Session => _session;

    public bool HasSelection => _session?.HasSelection ?? false;

    public bool IsSoftwareRendering => _device?.IsSoftware ?? false;

    internal TerminalView? View => _view;

    internal TerminalRenderer? Renderer => _renderer;

    internal int Columns { get; private set; } = 80;

    internal int Rows { get; private set; } = 24;

    internal (int X, int Y)? Cursor { get; private set; }

    // For the tests.
    internal int FramesPresented { get; private set; }

    // The size the control would give a terminal opened now, at its current size and font.
    public TerminalSize CurrentSize()
    {
        EnsureRenderer();
        var grid = _renderer!.Grid;
        var (columns, rows) = grid.Fit(PixelWidth(), PixelHeight());
        if (_panel.ActualWidth < 1 || _panel.ActualHeight < 1)
        {
            (columns, rows) = (80, 24);
        }

        return new TerminalSize(columns, rows, grid.CellWidth, grid.CellHeight);
    }

    public TerminalTheme CurrentTheme() => Palette().Theme;

    // Takes a session opened with CurrentSize and CurrentTheme; the control owns its view from here on.
    public void Attach(TerminalSession session)
    {
        ArgumentNullException.ThrowIfNull(session);
        ObjectDisposedException.ThrowIf(_disposed, this);
        DetachSession();
        _session = session;
        _view = session.OpenView();
        Resize();
        TrySetTheme();
        session.AcceptClipboardWrites(primary: false);
        _reportedFocus = false;
        ReportFocus();

        Drain();
        Invalidate();
    }

    // The view goes with the session; the control shows nothing until the next Attach.
    public void DetachSession()
    {
        EndSelectionDrag();
        _pressed.Clear();
        _waiting = null;
        _lastText = string.Empty;
        _lastSelection = null;
        _view?.Dispose();
        _view = null;
        _session = null;
        _links = [];
        Cursor = null;
    }

    // Thread-safe: the open's callback, which runs on the core's thread, schedules one drain on the UI thread.
    public void EventsPending()
    {
        if (Interlocked.Exchange(ref _drainQueued, 1) == 0 && !_dispatcher.TryEnqueueUi(Drain))
        {
            Interlocked.Exchange(ref _drainQueued, 0);
        }
    }

    public void FocusTerminal() => Focus(FocusState.Programmatic);

    // False when nothing was selected or the clipboard stayed busy.
    public bool Copy() => _session?.SelectionText() is { Length: > 0 } text && ClipboardText.TrySet(text);

    // A paste the core refuses, as one too long or one for a program that ended, is said through PasteRefused.
    public async Task PasteAsync()
    {
        if (_session is not { } session || await ClipboardText.TryGetAsync().ConfigureAwait(true) is not { Length: > 0 } text
            || !ReferenceEquals(session, _session))
        {
            return;
        }

        try
        {
            try
            {
                session.Paste(text, allowUnsafe: false);
                ScrollToBottomOnInput();
            }
            catch (TableProException exception) when (exception.Code == "terminal.paste_unsafe")
            {
                if (ConfirmUnsafePaste is { } confirm && await confirm(text).ConfigureAwait(true)
                    && ReferenceEquals(session, _session))
                {
                    session.Paste(text, allowUnsafe: true);
                    ScrollToBottomOnInput();
                }
            }
        }
        catch (TableProException exception)
        {
            PasteRefused?.Invoke(this, exception.Error);
        }
        catch (ObjectDisposedException)
        {
            // The tab closed while the question was open.
        }
    }

    public void SelectAll()
    {
        _session?.SelectAll();
        Invalidate();
    }

    public void ClearScreen()
    {
        _session?.Clear();
        Invalidate();
    }

    public void ScrollToBottom() => Scroll(TerminalScroll.Bottom.Instance);

    // Calls before the next frame give one frame.
    public void Invalidate()
    {
        if (_renderQueued || _disposed)
        {
            return;
        }

        _renderQueued = true;
        _dispatcher.TryEnqueueUi(DispatcherQueuePriority.Normal, Render);
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        Unhook();
        DetachSession();
        _tsf?.Dispose();
        _tsf = null;
        _renderer?.Dispose();
        _renderer = null;
        _device?.Dispose();
        _device = null;
    }

    protected override AutomationPeer OnCreateAutomationPeer() => _peer = new TerminalAutomationPeer(this);

    internal void Scroll(TerminalScroll target)
    {
        try
        {
            _session?.Scroll(target);
        }
        catch (TableProException)
        {
            // A session that ended keeps its last screen, which no longer scrolls.
        }

        Invalidate();
    }

    private void Drain()
    {
        Interlocked.Exchange(ref _drainQueued, 0);
        if (_session is not { } session)
        {
            return;
        }

        foreach (var terminalEvent in session.DrainEvents())
        {
            if (terminalEvent is TerminalEvent.Redraw)
            {
                Invalidate();
            }
            else if (terminalEvent is TerminalEvent.ClipboardWrite { Primary: false } write)
            {
                TakeClipboardWrite(write.Text);
            }
            else
            {
                EventReceived?.Invoke(this, terminalEvent);
            }
        }
    }

    private unsafe void Render()
    {
        _renderQueued = false;
        if (_device is not { HasTarget: true } device || _renderer is null || _disposed)
        {
            return;
        }

        if (device.NeedsRecovery)
        {
            RecoverDevice(lost: false);
            return;
        }

        if (!device.TryBeginFrame())
        {
            RenderOnNextTick();
            return;
        }

        var context = device.Context;
        context->BeginDraw();
        if (_view is { } view && view.TryFetch(out var frame))
        {
            Remember(frame);
            var state = new DrawState(Palette(), _focused && _windowActive, _composition, _hoverLink, _links);
            _renderer.Draw(context, frame, state);
        }
        else
        {
            var background = ThemeColors.ToD2D(Palette().Background);
            context->Clear(&background);
        }

        if (!device.EndDrawAndPresent())
        {
            RecoverDevice(lost: true);
            return;
        }

        FramesPresented++;

        if (_view?.TakeAnnouncement() is { } announcement)
        {
            _peer?.Announce(announcement);
        }

        RaiseAutomationChanges();
    }

    // Text and selection changes apart, each only when the frame drawn changed it, so a hover or a focus change says
    // nothing to a screen reader.
    private void RaiseAutomationChanges()
    {
        if (_peer is not { } peer || _view is not { } view)
        {
            return;
        }

        var text = view.Text;
        if (!string.Equals(text, _lastText, StringComparison.Ordinal))
        {
            _lastText = text;
            peer.RaiseTextChanged();
        }

        var selection = view.Selection ?? (view.Caret is { } caret ? (caret, caret) : null);
        if (selection != _lastSelection)
        {
            _lastSelection = selection;
            peer.RaiseSelectionChanged();
        }
    }

    // What the pointer, the input method and UI Automation read between frames, from the frame just drawn.
    private void Remember(in TerminalFrame frame)
    {
        Columns = frame.Columns;
        Rows = frame.RowCount;
        Cursor = frame.CursorInViewport ? (frame.CursorX, frame.CursorY) : null;
        _links = frame.LinkCount > 0 ? frame.Links.ToArray() : [];
        // A frame numbers its links afresh, so the one under the pointer is found again in this one before it is drawn.
        HoverAtPointer();
        _settingScroll = true;
        // Hidden in place, so the cells' width never changes and the program is not resized when history starts.
        var hidden = frame.IsAlternateScreen || frame.ScrollbarTotal <= frame.ScrollbarLength;
        _scrollBar.Opacity = hidden ? 0 : 1;
        _scrollBar.IsHitTestVisible = !hidden;
        _scrollBar.IsEnabled = !hidden;
        _scrollBar.Maximum = Math.Max(0, frame.ScrollbarTotal - frame.ScrollbarLength);
        _scrollBar.ViewportSize = frame.ScrollbarLength;
        _scrollBar.LargeChange = Math.Max(1, frame.ScrollbarLength - 1);
        _scrollBar.Value = Math.Clamp(frame.ScrollbarOffset, 0, _scrollBar.Maximum);
        _settingScroll = false;
    }

    private void RenderOnNextTick()
    {
        if (_waitingForTick)
        {
            return;
        }

        _waitingForTick = true;
        CompositionTarget.Rendering += OnRenderingTick;
    }

    private void OnRenderingTick(object? sender, object e)
    {
        CompositionTarget.Rendering -= OnRenderingTick;
        _waitingForTick = false;
        Invalidate();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (_disposed)
        {
            return;
        }

        // A flyout keeps the window it first opened in (microsoft/microsoft-ui-xaml#10207); a tab can move the control.
        if (ContextFlyout?.XamlRoot is { } shown && !ReferenceEquals(shown, XamlRoot))
        {
            ContextFlyout = BuildContextMenu();
        }

        _loaded = true;
        Unhook();
        Hook();
        EnsureRenderer();
        AttachSwapChain();
        _tsf ??= TsfInput.Create(new TsfHost(this));
    }

    // TabView unloads a tab's content on every switch; a hidden terminal gives its buffers back and keeps its session.
    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        if (IsLoaded)
        {
            return;
        }

        _loaded = false;
        EndSelectionDrag();
        Unhook();
        _device?.Detach();
    }

    // Only while loaded, in the window the control is in now, since a tab can be dragged to another one.
    private void Hook()
    {
        _uiSettings.ColorValuesChanged += OnColorValuesChanged;
        if (XamlRoot?.ContentIslandEnvironment?.AppWindowId is { Value: not 0 } window)
        {
            _activation = Microsoft.UI.Input.InputActivationListener.GetForWindowId(window);
            _activation.InputActivationChanged += OnInputActivationChanged;
            _windowActive = _activation.State != Microsoft.UI.Input.InputActivationState.Deactivated;
        }

        // System colors may have changed while another tab was shown.
        ApplyColors();
    }

    private void Unhook()
    {
        _uiSettings.ColorValuesChanged -= OnColorValuesChanged;
        if (_activation is not null)
        {
            _activation.InputActivationChanged -= OnInputActivationChanged;
            _activation = null;
        }

        if (_waitingForTick)
        {
            CompositionTarget.Rendering -= OnRenderingTick;
            _waitingForTick = false;
        }
    }

    private void OnColorValuesChanged(Windows.UI.ViewManagement.UISettings sender, object args) =>
        _dispatcher.TryEnqueueUi(ApplyColors);

    private unsafe void EnsureRenderer()
    {
        if (_device is null)
        {
            _device = new GraphicsDevice(forceSoftware: false);
            _renderer = new TerminalRenderer(_device.DWrite);
            ConfigureFont();
        }
    }

    private void ConfigureFont()
    {
        if (_renderer is null)
        {
            return;
        }

        _renderer.Configure(_fontFamily, _fontSize, DisplayScale());
        Resize();
        Invalidate();
    }

    private void AttachSwapChain()
    {
        if (!_loaded || _device is null || _device.HasSwapChain || _panel.ActualWidth < 1 || _panel.ActualHeight < 1)
        {
            return;
        }

        if (_device.NeedsRecovery)
        {
            _device.Recover(lost: false);
            _renderer?.ForgetDevice();
        }

        try
        {
            _device.Attach(_panel, PixelWidth(), PixelHeight(), _panel.CompositionScaleX, _panel.CompositionScaleY);
        }
        catch (COMException exception) when (GraphicsDevice.IsDeviceLoss(exception.HResult))
        {
            _device.Recover(lost: true);
            _renderer?.ForgetDevice();
            _device.Attach(_panel, PixelWidth(), PixelHeight(), _panel.CompositionScaleX, _panel.CompositionScaleY);
        }

        Invalidate();
    }

    private void RecoverDevice(bool lost)
    {
        _device!.Recover(lost);
        _renderer?.ForgetDevice();
        AttachSwapChain();
    }

    private void OnScaleChanged()
    {
        if (_renderer is { } renderer && Math.Abs(renderer.Scale - DisplayScale()) > 0.001)
        {
            ConfigureFont();
        }

        OnViewResized();
    }

    private void OnViewResized()
    {
        if (_device is null || !_device.HasSwapChain)
        {
            AttachSwapChain();
            Resize();
            return;
        }

        if (_device.NeedsRecovery)
        {
            RecoverDevice(lost: false);
            return;
        }

        try
        {
            _device.Resize(PixelWidth(), PixelHeight(), _panel.CompositionScaleX, _panel.CompositionScaleY);
        }
        catch (COMException exception) when (GraphicsDevice.IsDeviceLoss(exception.HResult))
        {
            RecoverDevice(lost: true);
            return;
        }

        Resize();
        Invalidate();
    }

    // The terminal follows the view's size in whole cells; the program hears of a change only.
    private void Resize()
    {
        if (_session is not { } session || _panel.ActualWidth < 1 || _panel.ActualHeight < 1 || _renderer is null)
        {
            return;
        }

        var size = CurrentSize();
        try
        {
            session.Resize(size);
        }
        catch (TableProException)
        {
            // A session that ended keeps its last screen at the size it had.
        }
    }

    private void ApplyColors()
    {
        _palette = null;
        TrySetTheme();
        Invalidate();
    }

    private void TrySetTheme()
    {
        try
        {
            _session?.SetTheme(Palette().Theme);
        }
        catch (TableProException)
        {
            // A session that ended keeps the colors it had.
        }
    }

    private TerminalPalette Palette() =>
        _palette ??= TerminalPalette.Resolve(
            ActualTheme,
            ColorSchemes.Find(ActualTheme == ElementTheme.Dark ? _darkScheme : _lightScheme));

    private void OnScrollBarChanged(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (!_settingScroll)
        {
            Scroll(new TerminalScroll.Row((long)Math.Round(e.NewValue)));
        }
    }

    private void OnFocusChanged(bool focused)
    {
        _focused = focused;
        if (focused)
        {
            _tsf?.Focus();
        }
        else
        {
            _tsf?.Unfocus();
            ReleaseKeys();
        }

        ReportFocus();
        Invalidate();
    }

    // Alt+Tab leaves the element focused in an inactive window, so the window's activation counts too.
    private void OnInputActivationChanged(Microsoft.UI.Input.InputActivationListener sender, Microsoft.UI.Input.InputActivationListenerActivationChangedEventArgs args)
    {
        _windowActive = sender.State != Microsoft.UI.Input.InputActivationState.Deactivated;
        if (!_windowActive)
        {
            ReleaseKeys();
        }

        ReportFocus();
        Invalidate();
    }

    // A program that asked for focus reports hears of each change of the two together, once.
    private void ReportFocus()
    {
        var focused = HasKeyboard;
        if (focused != _reportedFocus && _session is { } session)
        {
            _reportedFocus = focused;
            session.SendFocus(focused);
            if (focused)
            {
                KeyboardTaken?.Invoke(this, EventArgs.Empty);
            }
        }
    }

    private float DisplayScale() => (float)Math.Max(0.5, _panel.CompositionScaleX > 0 ? _panel.CompositionScaleX : XamlRoot?.RasterizationScale ?? 1);

    private int PixelWidth() => (int)Math.Ceiling(_panel.ActualWidth * _panel.CompositionScaleX);

    private int PixelHeight() => (int)Math.Ceiling(_panel.ActualHeight * _panel.CompositionScaleY);
}
