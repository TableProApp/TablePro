using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using TablePro.Graphics.Input;
using TablePro.Interop;
using TablePro.Terminal.Model;
using TerraFX.Interop.Windows;
using Windows.Foundation;
using Windows.System;
using static TerraFX.Interop.Windows.Windows;

namespace TablePro.Terminal;

// Keys go to the program by their place on the keyboard (docs/decisions/0048-terminal-tabs.md, Keys). A key that makes
// text waits for CharacterReceived, so a dead key's or AltGr's character is the one Windows made; every other key
// is sent from KeyDown and kept from the app's accelerators.
public sealed partial class TerminalControl
{
    private const int VirtualProcessKey = 229;
    private const ushort VirtualPacket = 0xE7;
    private const uint NoStateChange = 0x4;

    // Each key the program heard pressed, as it was sent, so its release carries the same layout facts.
    private readonly Dictionary<GhosttyKey, TerminalKey> _pressed = [];
    private ushort? _copyKey;
    private TerminalKey? _waiting;
    private bool _swallowCharacter;
    private char _highSurrogate;
    private string _composition = string.Empty;

    public bool IsComposing => _tsf?.HasActiveComposition == true || _composition.Length > 0;

    // The key's place on the keyboard. Input that names a virtual key alone, as automation and some remote tools send
    // it, comes with no scan code, so the layout's own for that key stands in.
    public static (ushort ScanCode, bool Extended) KeyPlace(KeyRoutedEventArgs e)
    {
        ArgumentNullException.ThrowIfNull(e);
        var scanCode = (ushort)e.KeyStatus.ScanCode;
        if (scanCode != 0 || (ushort)e.Key == VirtualPacket)
        {
            return (scanCode, e.KeyStatus.IsExtendedKey);
        }

        var mapped = MapVirtualKeyW((uint)e.Key, MAPVK_VK_TO_VSC_EX);
        return ((ushort)(mapped & 0xFF), e.KeyStatus.IsExtendedKey || (mapped & 0xFF00) is 0xE000 or 0xE100);
    }

    protected override void OnKeyDown(KeyRoutedEventArgs e)
    {
        ArgumentNullException.ThrowIfNull(e);
        // Keys typed into a box the host lays over the terminal bubble up here; they are the box's.
        if (!ReferenceEquals(e.OriginalSource, this))
        {
            base.OnKeyDown(e);
            return;
        }

        _tsf?.FlushPendingComposition();
        _swallowCharacter = false;
        // While the input method composes, its keys are its own.
        if (IsComposing || (int)e.Key == VirtualProcessKey)
        {
            base.OnKeyDown(e);
            return;
        }

        // A modifier alone reaches the program, which a console program in win32-input mode reads, and stays unhandled.
        var (scanCode, extended) = KeyPlace(e);
        if (IsModifier(e.Key))
        {
            SendModifier((ushort)e.Key, scanCode, extended, e.KeyStatus.WasKeyDown);
            base.OnKeyDown(e);
            return;
        }

        var held = Held();
        var virtualKey = (ushort)e.Key;
        // A held Ctrl+C that copied stays a copy until it is released, so its repeats never interrupt the program.
        if (_copyKey == scanCode && e.KeyStatus.WasKeyDown)
        {
            e.Handled = true;
            return;
        }

        switch (AppKeys.Route(virtualKey, scanCode, held, HasSelection))
        {
            case KeyRoute.App:
            case KeyRoute.PreviousPrompt or KeyRoute.NextPrompt when !HasPromptMarks:
                base.OnKeyDown(e);
                return;
            case KeyRoute.PreviousPrompt:
                JumpToPrompt(-1);
                break;
            case KeyRoute.NextPrompt:
                JumpToPrompt(1);
                break;
            case KeyRoute.Copy:
                // A copy the clipboard refused keeps the selection, so the next Ctrl+C copies again.
                if (Copy())
                {
                    _session?.ClearSelection();
                    Invalidate();
                }

                _copyKey = scanCode;
                break;
            case KeyRoute.Paste:
                _ = PasteAsync();
                break;
            case KeyRoute.SelectAll:
                SelectAll();
                break;
            case KeyRoute.Find:
                FindRequested?.Invoke(this, EventArgs.Empty);
                break;
            case KeyRoute.ScrollPageUp:
                Scroll(new TerminalScroll.Delta(-Math.Max(1, Rows - 1)));
                break;
            case KeyRoute.ScrollPageDown:
                Scroll(new TerminalScroll.Delta(Math.Max(1, Rows - 1)));
                break;
            case KeyRoute.ScrollLineUp:
                Scroll(new TerminalScroll.Delta(-1));
                break;
            case KeyRoute.ScrollLineDown:
                Scroll(new TerminalScroll.Delta(1));
                break;
            case KeyRoute.ScrollTop:
                Scroll(TerminalScroll.Top.Instance);
                break;
            case KeyRoute.ScrollBottom:
                Scroll(TerminalScroll.Bottom.Instance);
                break;
            default:
                // A key that makes text stays unhandled: WinUI raises no CharacterReceived after a handled KeyDown, and
                // no accelerator takes a key with no Ctrl or only AltGr's.
                if (!SendKeyDown(virtualKey, scanCode, extended, e.KeyStatus.WasKeyDown, held))
                {
                    base.OnKeyDown(e);
                    return;
                }

                break;
        }

        e.Handled = true;
    }

    protected override void OnKeyUp(KeyRoutedEventArgs e)
    {
        ArgumentNullException.ThrowIfNull(e);
        var (scanCode, extended) = KeyPlace(e);
        if (_copyKey == scanCode)
        {
            _copyKey = null;
        }

        var key = TerminalKeys.KeyOf(scanCode, extended, (ushort)e.Key);
        if (!ReferenceEquals(e.OriginalSource, this) || !_pressed.Remove(key, out var pressed) || _session is not { } session)
        {
            base.OnKeyUp(e);
            return;
        }

        session.SendKey(pressed with
        {
            Modifiers = TerminalKeys.Bits(Held()),
            ConsumedModifiers = 0,
            Action = TerminalKeyAction.Release,
            Text = null,
        });
        // A modifier's release stays unhandled, as its press did.
        e.Handled = !IsModifier(e.Key);
    }

    // False leaves the key unhandled: one with no place on the keyboard the library knows, as a packet of text, and one
    // that makes text, whose character CharacterReceived brings.
    private bool SendKeyDown(ushort virtualKey, ushort scanCode, bool extended, bool repeat, KeyModifiers held)
    {
        var key = TerminalKeys.KeyOf(scanCode, extended, virtualKey);
        if (key == GhosttyKey.Unidentified || virtualKey == VirtualPacket)
        {
            return false;
        }

        var (text, dead) = LayoutText(virtualKey, scanCode, shifted: true);
        var (unshifted, _) = LayoutText(virtualKey, scanCode, shifted: false);
        var timing = KeyText.When(text, dead, held);
        // While the program starts, its keys are still its own: none reaches an accelerator, and none is sent.
        if (_session is not { } session)
        {
            return timing == KeyTiming.Now;
        }

        var action = repeat ? TerminalKeyAction.Repeat : TerminalKeyAction.Press;
        var mods = TerminalKeys.Bits(held);
        var win32 = new TerminalWin32Key(virtualKey, scanCode, extended, null);
        _waiting = null;
        switch (timing)
        {
            case KeyTiming.Composing:
                return false;
            case KeyTiming.WithCharacter:
                _waiting = new TerminalKey((uint)key, mods, 0, action, null, KeyText.Scalar(unshifted), win32);
                return false;
            default:
                var sent = KeyText.IsControl(text ?? string.Empty) ? null : text;
                _swallowCharacter = sent is not null;
                var now = new TerminalKey(
                    (uint)key, mods, KeyText.Consumed(held, sent, unshifted), action, sent, KeyText.Scalar(unshifted),
                    win32 with { Character = text is { Length: 1 } ? text[0] : null });
                _pressed[key] = now;
                session.SendKey(now);
                ScrollToBottomOnInput();
                return true;
        }
    }

    private void OnCharacterReceived(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (IsComposing || !ReferenceEquals(e.OriginalSource, this) || _session is not { } session)
        {
            return;
        }

        var character = e.Character;
        e.Handled = true;
        if (_swallowCharacter)
        {
            _swallowCharacter = false;
            return;
        }

        if (char.IsHighSurrogate(character))
        {
            _highSurrogate = character;
            return;
        }

        if (char.IsControl(character))
        {
            _waiting = null;
            return;
        }

        var text = char.IsLowSurrogate(character) && _highSurrogate != 0
            ? new string([_highSurrogate, character])
            : character.ToString();
        _highSurrogate = '\0';
        if (_waiting is { } waiting)
        {
            _waiting = null;
            var key = (GhosttyKey)waiting.Key;
            var held = Held();
            var unshifted = waiting.Unshifted is { } scalar ? char.ConvertFromUtf32(scalar) : null;
            var typed = waiting with
            {
                Text = text,
                ConsumedModifiers = KeyText.Consumed(held, text, unshifted),
                Win32 = waiting.Win32 is { } win32 ? win32 with { Character = text.Length == 1 ? text[0] : null } : null,
            };
            _pressed[key] = typed;
            session.SendKey(typed);
        }
        else
        {
            // Text no key on the keyboard made, as the touch keyboard and a packet from SendInput send.
            session.WriteText(text);
        }

        ScrollToBottomOnInput();
    }

    // Focus that left before a key came up takes its release with it, so a program in win32-input mode never sees a
    // modifier stuck down.
    private void ReleaseKeys()
    {
        if (_session is { } session)
        {
            foreach (var pressed in _pressed.Values)
            {
                session.SendKey(pressed with { Modifiers = 0, ConsumedModifiers = 0, Action = TerminalKeyAction.Release, Text = null });
            }
        }

        _pressed.Clear();
        _waiting = null;
        _copyKey = null;
    }

    private void SendModifier(ushort virtualKey, ushort scanCode, bool extended, bool repeat)
    {
        var key = TerminalKeys.KeyOf(scanCode, extended, virtualKey);
        if (_session is not { } session || key == GhosttyKey.Unidentified)
        {
            return;
        }

        var press = new TerminalKey(
            (uint)key,
            TerminalKeys.Bits(Held()),
            0,
            repeat ? TerminalKeyAction.Repeat : TerminalKeyAction.Press,
            null,
            null,
            new TerminalWin32Key(virtualKey, scanCode, extended, null));
        _pressed[key] = press;
        session.SendKey(press);
    }

    // Typing and pasting return a viewport scrolled back into history to the prompt, as every terminal does.
    private void ScrollToBottomOnInput()
    {
        if (_scrollBar.IsEnabled && _scrollBar.Value < _scrollBar.Maximum)
        {
            Scroll(TerminalScroll.Bottom.Instance);
        }
    }

    // The character the layout gives the key with the modifiers held, read without touching the keyboard's state, so a
    // pending dead key still composes as Windows translates the message.
    private static unsafe (string? Text, bool Dead) LayoutText(ushort virtualKey, ushort scanCode, bool shifted)
    {
        var state = stackalloc byte[256];
        if (!GetKeyboardState(state))
        {
            return (null, false);
        }

        if (!shifted)
        {
            foreach (var modifier in new[] { 0x10, 0x11, 0x12, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x14 })
            {
                state[modifier] = 0;
            }
        }

        var buffer = stackalloc char[8];
        var written = ToUnicodeEx(virtualKey, scanCode, state, buffer, 8, NoStateChange, GetKeyboardLayout(0));
        return written switch
        {
            < 0 => (null, true),
            0 => (null, false),
            _ => (new string(buffer, 0, written), false),
        };
    }

    private static KeyModifiers Held()
    {
        var held = KeyModifiers.None;
        void Add(int virtualKey, KeyModifiers modifier)
        {
            if ((GetKeyState(virtualKey) & 0x8000) != 0)
            {
                held |= modifier;
            }
        }

        Add(0xA0, KeyModifiers.LeftShift);
        Add(0xA1, KeyModifiers.RightShift);
        Add(0xA2, KeyModifiers.LeftControl);
        Add(0xA3, KeyModifiers.RightControl);
        Add(0xA4, KeyModifiers.LeftAlt);
        Add(0xA5, KeyModifiers.RightAlt);
        Add(0x5B, KeyModifiers.LeftWindows);
        Add(0x5C, KeyModifiers.RightWindows);
        if ((GetKeyState(0x14) & 1) != 0)
        {
            held |= KeyModifiers.CapsLock;
        }

        if ((GetKeyState(0x90) & 1) != 0)
        {
            held |= KeyModifiers.NumLock;
        }

        return held;
    }

    private static bool IsModifier(VirtualKey key) => key is VirtualKey.Shift or VirtualKey.Control or VirtualKey.Menu
        or VirtualKey.LeftShift or VirtualKey.RightShift or VirtualKey.LeftControl or VirtualKey.RightControl
        or VirtualKey.LeftMenu or VirtualKey.RightMenu or VirtualKey.LeftWindows or VirtualKey.RightWindows
        or VirtualKey.CapitalLock or VirtualKey.NumberKeyLock;

    internal HWND WindowHandle
    {
        get
        {
            var id = XamlRoot?.ContentIslandEnvironment?.AppWindowId;
            return id is { } windowId ? (HWND)Win32Interop.GetWindowFromWindowId(windowId) : HWND.NULL;
        }
    }

    // TSF wants screen pixels.
    internal RECT ToScreen(Rect rect)
    {
        var scale = XamlRoot?.RasterizationScale ?? 1;
        var origin = _panel.TransformToVisual(null).TransformPoint(new Point(rect.X, rect.Y));
        var client = new POINT
        {
            x = (int)Math.Round(origin.X * scale),
            y = (int)Math.Round(origin.Y * scale),
        };
        unsafe
        {
            ClientToScreen(WindowHandle, &client);
        }

        return new RECT
        {
            left = client.x,
            top = client.y,
            right = client.x + (int)Math.Round(rect.Width * scale),
            bottom = client.y + (int)Math.Round(rect.Height * scale),
        };
    }

    // WinUI's UIA bridge maps client pixels to the screen itself, so these stay client.
    internal Rect ToUiaClient(Rect rect)
    {
        var scale = XamlRoot?.RasterizationScale ?? 1;
        var origin = _panel.TransformToVisual(null).TransformPoint(new Point(rect.X, rect.Y));
        return new Rect(origin.X * scale, origin.Y * scale, rect.Width * scale, rect.Height * scale);
    }

    internal Point FromUiaClient(Point client)
    {
        var scale = XamlRoot?.RasterizationScale ?? 1;
        return _panel.TransformToVisual(null).Inverse.TransformPoint(new Point(client.X / scale, client.Y / scale));
    }

    // A cell's rectangle in the view's DIPs.
    internal Rect CellRect(int x, int y, int width = 1, int height = 1)
    {
        if (_renderer is not { } renderer)
        {
            return default;
        }

        return new Rect(
            renderer.PaddingX + x * renderer.CellWidth,
            renderer.PaddingY + y * renderer.CellHeight,
            Math.Max(1, width) * renderer.CellWidth,
            Math.Max(1, height) * renderer.CellHeight);
    }

    private Rect CursorRect() => Cursor is { } cursor ? CellRect(cursor.X, cursor.Y) : CellRect(0, 0);

    private sealed class TsfHost(TerminalControl terminal) : ITsfHost
    {
        public HWND Window => terminal.WindowHandle;

        public RECT CaretScreenRect() => terminal.ToScreen(terminal.CursorRect());

        public RECT ViewScreenRect() => terminal.ToScreen(new Rect(0, 0, terminal._panel.ActualWidth, terminal._panel.ActualHeight));

        // The composition still under way is ShowComposition's, which TSF calls first, so a partial commit keeps it.
        public void Commit(string text)
        {
            if (text.Length > 0 && terminal._session is { } session)
            {
                session.WriteText(text);
                terminal.ScrollToBottomOnInput();
            }

            terminal.Invalidate();
        }

        public void ShowComposition(string text, int caret, IReadOnlyList<CompositionRun> runs)
        {
            if (text.Length == 0 && terminal._composition.Length == 0)
            {
                return;
            }

            terminal._composition = text;
            terminal.Invalidate();
        }
    }
}
