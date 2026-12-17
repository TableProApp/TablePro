using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Columns and rows of cells, and a cell's size in pixels, which the program hears of through TIOCGWINSZ's twin.
public sealed record TerminalSize(int Columns, int Rows, int CellWidth, int CellHeight);

public readonly record struct TerminalColor(byte Red, byte Green, byte Blue);

// Cursor null draws the cursor in the foreground color. Palette holds ANSI colors 0 to 15 at most; the rest are the
// library's own.
public sealed record TerminalTheme(
    TerminalColor Foreground,
    TerminalColor Background,
    TerminalColor? Cursor,
    IReadOnlyList<TerminalColor> Palette);

// WorkingDirectory null is the home folder. Environment is set after the terminal's own variables, then
// RemovedVariables go.
public sealed record TerminalOptions(TerminalSize Size, TerminalTheme Theme)
{
    public int ScrollbackLines { get; init; } = 10_000;

    public string? WorkingDirectory { get; init; }

    public IReadOnlyDictionary<string, string> Environment { get; init; } = new Dictionary<string, string>();

    public IReadOnlyList<string> RemovedVariables { get; init; } = [];

    public string AppVersion { get; init; } = string.Empty;
}

// In order; Exited is always the last and comes once.
public abstract record TerminalEvent
{
    private TerminalEvent()
    {
    }

    // Fetch a frame; at most one waits.
    public sealed record Redraw : TerminalEvent;

    public sealed record TitleChanged(string Title) : TerminalEvent;

    // The raw OSC 7 URI, or the bare path OSC 9 and OSC 1337 send.
    public sealed record WorkingDirectoryChanged(string Uri) : TerminalEvent;

    public sealed record Bell : TerminalEvent;

    // A program's copy, decoded and within the paste limit, sent only while the terminal has the focus and the app takes
    // writes (AcceptClipboardWrites). No program reads the clipboard.
    public sealed record ClipboardWrite(string Text, bool Primary) : TerminalEvent;

    // OSC 9 has no title. The core passes at most 3 in 10 seconds.
    public sealed record Notification(string Title, string Body) : TerminalEvent;

    public sealed record Exited(int? Code, int? Signal) : TerminalEvent;
}

public enum TerminalKeyAction
{
    Press,
    Repeat,
    Release,
}

// Windows' own record of the key, which the program reads in win32-input mode.
public readonly record struct TerminalWin32Key(ushort VirtualKey, ushort ScanCode, bool Extended, char? Character);

// Key is a GhosttyKey value, the W3C UI Events code set. Modifier bits: 1 Shift, 2 Ctrl, 4 Alt, 8 Super, 16 Caps Lock,
// 32 Num Lock, then 64, 128, 256 and 512 for the right-hand Shift, Ctrl, Alt and Super. ConsumedModifiers are the ones
// the layout used up to make Text, as Shift for "A".
public sealed record TerminalKey(
    uint Key,
    ushort Modifiers,
    ushort ConsumedModifiers,
    TerminalKeyAction Action,
    string? Text,
    int? Unshifted,
    TerminalWin32Key? Win32);

public enum TerminalMouseAction
{
    Press,
    Release,
    Motion,
}

// Four to Seven are the wheel: up, down, left, right.
public enum TerminalMouseButton
{
    Left,
    Right,
    Middle,
    Four,
    Five,
    Six,
    Seven,
}

// Button null is motion with no button held. X and Y are pixels from the surface's top left.
public sealed record TerminalMouse(TerminalMouseAction Action, TerminalMouseButton? Button, ushort Modifiers, float X, float Y);

// The drawn area in pixels and the padding around the cells.
public sealed record TerminalSurface(
    int Width,
    int Height,
    int CellWidth,
    int CellHeight,
    int PaddingTop,
    int PaddingBottom,
    int PaddingLeft,
    int PaddingRight);

public abstract record TerminalScroll
{
    private TerminalScroll()
    {
    }

    public sealed record Top : TerminalScroll
    {
        public static Top Instance { get; } = new();
    }

    public sealed record Bottom : TerminalScroll
    {
        public static Bottom Instance { get; } = new();
    }

    public sealed record Delta(int Rows) : TerminalScroll;

    public sealed record Row(long Index) : TerminalScroll;

    // To the nth prompt up (negative) or down.
    public sealed record Prompt(int Count) : TerminalScroll;
}

// Column X and row Y from the top of the viewport.
public readonly record struct TerminalCell(int X, int Y);

// Selected 0 is the newest match, the one nearest the bottom.
// Pending: part of the scrollback is still unread, as after a resize restarts the search; ask again.
public sealed record TerminalSearchState(long Total, long? Selected, bool Pending = false);

// Start and End are null where that end lies outside the viewport.
public sealed record TerminalSearchMatch(long Index, long Total, TerminalCell? Start, TerminalCell? End);

public enum TerminalTextRange
{
    // One line per screen row.
    Viewport,

    // Scrollback and the screen, wrapped lines joined.
    Scrollback,

    // The text a copy puts on the clipboard.
    Selection,
}

// A shell or a client on a pseudo console. Every call returns at once; output arrives through the callback the open
// was given, which runs on a thread of the core's and only says that events wait. Disposing closes the program.
public sealed class TerminalSession : IDisposable
{
    private readonly Native.TerminalSession _session;
    private bool _disposed;

    internal TerminalSession(Native.TerminalSession session)
    {
        _session = session;
    }

    public bool MouseTracking => !_disposed && _session.MouseTracking();

    public bool HasSelection => !_disposed && _session.HasSelection();

    public bool IsClosed => _disposed || _session.IsClosed();

    public string Title => _disposed ? string.Empty : _session.Title();

    public string WorkingDirectory => _disposed ? string.Empty : _session.WorkingDirectory();

    // The shell marks its prompts and the primary screen shows.
    public bool HasPromptMarks => !_disposed && _session.HasPromptMarks();

    // 0 for a shell on an SSH server.
    public int ProcessId => _disposed ? 0 : checked((int)_session.Pid());

    // The account's shell, as a login shell where the platform has one. A wake can come before this returns, so the
    // caller drains once after it. A cancel after the spawn's last check returns the started terminal.
    public static async Task<TerminalSession> OpenShellAsync(
        TerminalOptions options,
        Action eventsPending,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(options);
        ArgumentNullException.ThrowIfNull(eventsPending);
        var request = new Native.TerminalRequest(
            new Native.TerminalCommand.LoginShell(),
            Mapping.TerminalSize(options.Size),
            checked((uint)options.ScrollbackLines),
            Mapping.TerminalTheme(options.Theme),
            Native.TerminalOptionAsAlt.Off,
            options.WorkingDirectory,
            Mapping.TerminalEnvironment(options.Environment),
            [.. options.RemovedVariables],
            options.AppVersion);
        var listener = new TerminalListener(eventsPending);
        var session = await CoreCall.RunAsync(
            token => Native.CoreMethods.OpenTerminal(request, listener, token),
            cancellationToken).ConfigureAwait(false);
        return new TerminalSession(session);
    }

    // Every event since the last drain, which also acknowledges the wake.
    public IReadOnlyList<TerminalEvent> DrainEvents() =>
        _disposed ? [] : [.. _session.DrainEvents().Select(Mapping.TerminalEvent)];

    // Text an input method committed, sent as it is. False once the session is closed.
    public bool WriteText(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return !_disposed && _session.WriteText(text);
    }

    // True when the key produced bytes for the program.
    public bool SendKey(TerminalKey key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return !_disposed && _session.Key(Mapping.TerminalKey(key));
    }

    // True when the program tracks the mouse and the event produced bytes for it.
    public bool SendMouse(TerminalMouse mouse, TerminalSurface surface)
    {
        ArgumentNullException.ThrowIfNull(mouse);
        ArgumentNullException.ThrowIfNull(surface);
        return !_disposed && _session.Mouse(Mapping.TerminalMouse(mouse), Mapping.TerminalSurface(surface));
    }

    // True when the program asked for focus reports and one was sent.
    public bool SendFocus(bool gained) => !_disposed && _session.Focus(gained);

    // allowUnsafe is the user's yes to terminal.paste_unsafe; terminal.paste_too_large and terminal.input_full carry
    // their limit in CoreError.Terminal.
    public void Paste(string text, bool allowUnsafe)
    {
        ArgumentNullException.ThrowIfNull(text);
        ObjectDisposedException.ThrowIf(_disposed, this);
        CoreCall.Run(() => _session.Paste(text, allowUnsafe));
    }

    public void Resize(TerminalSize size)
    {
        ArgumentNullException.ThrowIfNull(size);
        ObjectDisposedException.ThrowIf(_disposed, this);
        CoreCall.Run(() => _session.Resize(Mapping.TerminalSize(size)));
    }

    public void Scroll(TerminalScroll target)
    {
        ArgumentNullException.ThrowIfNull(target);
        ObjectDisposedException.ThrowIf(_disposed, this);
        CoreCall.Run(() => _session.Scroll(Mapping.Scroll(target)));
    }

    public void SetTheme(TerminalTheme theme)
    {
        ArgumentNullException.ThrowIfNull(theme);
        ObjectDisposedException.ThrowIf(_disposed, this);
        CoreCall.Run(() => _session.SetTheme(Mapping.TerminalTheme(theme)));
    }

    public void Select(TerminalCell start, TerminalCell end, bool rectangle)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        CoreCall.Run(() => _session.Select(Mapping.TerminalPoint(start), Mapping.TerminalPoint(end), rectangle));
    }

    // A drag starts on a cell: the selection goes, and ExtendSelection runs from that cell's content while the viewport
    // scrolls, output arrives or the drag scrolls past an edge.
    public void BeginSelection(TerminalCell at)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        CoreCall.Run(() => _session.BeginSelection(Mapping.TerminalPoint(at)));
    }

    // False with no drag under way. A first cell that left the scrollback, or one on the screen a program has since
    // left, ends the drag and clears the selection.
    public bool ExtendSelection(TerminalCell to, bool rectangle) =>
        !_disposed && CoreCall.Run(() => _session.ExtendSelection(Mapping.TerminalPoint(to), rectangle));

    // The selection stays as the drag left it, unless its first cell left the scrollback since the last extend: false
    // then, and the selection is cleared.
    public bool EndSelection() => _disposed || _session.EndSelection();

    // False when no word or line is under the cell.
    public bool SelectWord(TerminalCell at) =>
        !_disposed && CoreCall.Run(() => _session.SelectWord(Mapping.TerminalPoint(at)));

    public bool SelectLine(TerminalCell at) =>
        !_disposed && CoreCall.Run(() => _session.SelectLine(Mapping.TerminalPoint(at)));

    public bool SelectAll() => !_disposed && CoreCall.Run(_session.SelectAll);

    // The output of the command above the cursor's prompt. False with no marks or no output.
    public bool SelectLastOutput() => !_disposed && CoreCall.Run(_session.SelectLastOutput);

    // Until this is called a program is told its copy was refused; primary also takes what Linux calls the primary
    // selection, which Windows has not.
    public void AcceptClipboardWrites(bool primary)
    {
        if (!_disposed)
        {
            _session.AcceptClipboardWrites(primary);
        }
    }

    // The folder the program last reported, null unless it is on this PC and exists. Reads the disk, and a network drive
    // that stopped answering holds it, so it is never called on a UI thread.
    public string? LocalWorkingDirectory() => _disposed ? null : _session.LocalWorkingDirectory();

    public void ClearSelection()
    {
        if (!_disposed)
        {
            _session.ClearSelection();
        }
    }

    // The text a copy puts on the clipboard, null with nothing selected.
    public string? SelectionText() => _disposed ? null : _session.SelectionText();

    // Runs under the terminal's lock off the caller, as long as the scrollback takes.
    public async Task<TerminalSearchState> SearchAsync(string needle)
    {
        ArgumentNullException.ThrowIfNull(needle);
        ObjectDisposedException.ThrowIf(_disposed, this);
        var state = await CoreCall.RunAsync(() => _session.Search(needle)).ConfigureAwait(false);
        return Mapping.TerminalSearchState(state);
    }

    // The count and the current match without stepping, as output adds or trims matches.
    public TerminalSearchState SearchState() =>
        _disposed ? new TerminalSearchState(0, null) : Mapping.TerminalSearchState(_session.SearchState());

    // older moves up into history, the way a search from the prompt starts.
    public TerminalSearchMatch? SearchStep(bool older)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        return CoreCall.Run(() => _session.SearchStep(older)) is { } found ? Mapping.TerminalSearchMatch(found) : null;
    }

    public void ClearSearch()
    {
        if (!_disposed)
        {
            _session.ClearSearch();
        }
    }

    public async Task<string> GetTextAsync(TerminalTextRange range)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        return await CoreCall.RunAsync(() => _session.Text(Mapping.TextRange(range))).ConfigureAwait(false);
    }

    // Erases the scrollback and every row but the cursor's, which moves to the top; the program is sent nothing. The
    // alternate screen is left to its program.
    public void Clear()
    {
        if (!_disposed)
        {
            _session.Clear();
        }
    }

    // Waits until an SSH shell ended, then tells whether its connection took it; the answer can come a moment after
    // Exited. False at once for any other program.
    public Task<bool> ConnectionLostAsync() =>
        _disposed ? Task.FromResult(false) : CoreCall.RunAsync(_session.ConnectionLost);

    // Input stops, the program gets a hangup and, after a grace, a kill; Exited still arrives.
    public void Close()
    {
        if (!_disposed)
        {
            _session.Close();
        }
    }

    // Null while another view of this session is open. A view goes on showing the last screen after the session closes.
    public TerminalView? OpenView()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        var address = _session.OpenView();
        return address == 0 ? null : new TerminalView(address);
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _session.Close();
        _session.Dispose();
    }

    // The core calls it on a thread of its own and never after the session is dropped; a throw there loses only the wake.
    private sealed class TerminalListener(Action eventsPending) : Native.TerminalListener
    {
        public void EventsPending()
        {
            try
            {
                eventsPending();
            }
            catch (Exception)
            {
                // The core's thread must not see the app's exception.
            }
        }
    }

    internal static Native.TerminalListener Listener(Action eventsPending) => new TerminalListener(eventsPending);
}
