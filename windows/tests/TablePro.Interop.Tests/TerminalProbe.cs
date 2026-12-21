namespace TablePro.Interop.Tests;

// A terminal driven as the view drives it: each wake drains the events and fetches a frame, and the text model is read
// from the frame the view holds.
internal sealed class TerminalProbe : IDisposable
{
    public static readonly TimeSpan Wait = TimeSpan.FromSeconds(30);

    // On a busy runner PowerShell can take longer to start than a test waits for what it typed.
    private static readonly TimeSpan StartWait = TimeSpan.FromMinutes(2);

    private readonly SemaphoreSlim _pending = new(0);

    private TerminalProbe()
    {
    }

    public TerminalSession Session { get; private set; } = null!;

    public TerminalView View { get; private set; } = null!;

    public List<TerminalEvent> Events { get; } = [];

    public static TerminalOptions Options(int columns = 80, int rows = 24) => new(
        new TerminalSize(columns, rows, 8, 16),
        new TerminalTheme(new TerminalColor(0, 0, 0), new TerminalColor(255, 255, 255), null, []));

    public static async Task<TerminalProbe> OpenShellAsync(int columns = 80, int rows = 24)
    {
        var probe = new TerminalProbe();
        probe.Attach(await TerminalSession.OpenShellAsync(Options(columns, rows), probe.Wake));
        if (OperatingSystem.IsWindows()
            && !await probe.ShowsAsync(text => Lines(text).Any(line => line.EndsWith('>')), StartWait))
        {
            var screen = probe.Screen();
            probe.Dispose();
            Assert.Fail("The shell drew no prompt: " + screen);
        }

        return probe;
    }

    public static async Task<TerminalProbe> OpenAsync(Func<Action, Task<TerminalSession>> open)
    {
        var probe = new TerminalProbe();
        probe.Attach(await open(probe.Wake));
        return probe;
    }

    public void Type(string text) => Assert.True(Session.WriteText(text));

    public string Screen() => View.Text;

    // Reads until the text model holds what is asked for, or the wait runs out.
    public async Task<bool> ShowsAsync(Func<string, bool> condition, TimeSpan? timeout = null)
    {
        var deadline = DateTime.UtcNow + (timeout ?? Wait);
        while (true)
        {
            Drain();
            if (condition(View.Text))
            {
                return true;
            }

            var left = deadline - DateTime.UtcNow;
            if (left <= TimeSpan.Zero)
            {
                return false;
            }

            await _pending.WaitAsync(left < TimeSpan.FromMilliseconds(200) ? left : TimeSpan.FromMilliseconds(200));
        }
    }

    public Task<bool> ShowsLineAsync(string line, TimeSpan? timeout = null) =>
        ShowsAsync(text => Lines(text).Contains(line), timeout);

    public async Task<TerminalEvent.Exited?> ExitAsync(TimeSpan? timeout = null)
    {
        var deadline = DateTime.UtcNow + (timeout ?? Wait);
        while (DateTime.UtcNow < deadline)
        {
            Drain();
            if (Events.OfType<TerminalEvent.Exited>().FirstOrDefault() is { } exited)
            {
                return exited;
            }

            await _pending.WaitAsync(TimeSpan.FromMilliseconds(200));
        }

        return null;
    }

    public static IReadOnlyList<string> Lines(string text) =>
        [.. text.Split('\n').Select(line => line.TrimEnd('\r', ' '))];

    public void Drain()
    {
        Events.AddRange(Session.DrainEvents());
        View.TryFetch(out _);
    }

    public void Dispose()
    {
        View?.Dispose();
        Session?.Dispose();
        _pending.Dispose();
    }

    private void Attach(TerminalSession session)
    {
        Session = session;
        View = session.OpenView() ?? throw new InvalidOperationException("the session gave no view");
        Drain();
    }

    private void Wake() => _pending.Release();
}
