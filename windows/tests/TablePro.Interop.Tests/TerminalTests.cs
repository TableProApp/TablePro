using System.Diagnostics;
using System.Runtime.CompilerServices;
using TablePro.Interop.Native;

namespace TablePro.Interop.Tests;

// The terminal through the interop library, on the real core and the account's own shell. On Windows the test sits
// beside conpty.dll and OpenConsole.exe, so the shell runs on the host the app ships.
public sealed class TerminalTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-terminal-core-").FullName;
    private readonly TableProCore _core;

    public TerminalTests()
    {
        _core = TableProCore.Create(new HostConfiguration("test", _directory), new MemorySecretStore());
    }

    public void Dispose()
    {
        _core.Dispose();
        Directory.Delete(_directory, recursive: true);
    }

    [Fact]
    public async Task AShellEchoesIntoTheViewsTextModel()
    {
        using var probe = await TerminalProbe.OpenShellAsync();

        probe.Type("echo tp-ok\r");

        Assert.True(await probe.ShowsLineAsync("tp-ok"), probe.Screen());
        Assert.True(probe.View.LineCount > 0);
        Assert.NotNull(probe.View.Caret);
    }

    [Fact]
    public async Task ExitedComesLastAndOnce()
    {
        using var probe = await TerminalProbe.OpenShellAsync();

        probe.Type("exit\r");
        var exited = await probe.ExitAsync();
        await Task.Delay(300, TestContext.Current.CancellationToken);
        probe.Drain();

        Assert.NotNull(exited);
        Assert.Single(probe.Events.OfType<TerminalEvent.Exited>());
        Assert.IsType<TerminalEvent.Exited>(probe.Events[^1]);
        Assert.False(probe.Session.WriteText("x"));
    }

    [Fact]
    public async Task ASecondViewIsRefusedWhileTheFirstIsOpen()
    {
        using var probe = await TerminalProbe.OpenShellAsync();

        Assert.Null(probe.Session.OpenView());
        probe.View.Dispose();
        using var again = probe.Session.OpenView();

        Assert.NotNull(again);
    }

    [Fact]
    public async Task APasteThatCouldEndItsBracketWaitsForTheUsersYes()
    {
        using var probe = await TerminalProbe.OpenShellAsync();

        var error = Assert.Throws<TableProException>(() => probe.Session.Paste("echo hi\u001b[201~echo bye\n", false));

        Assert.Equal("terminal.paste_unsafe", error.Code);
    }

    [Fact]
    public async Task AResizeReachesTheFrame()
    {
        using var probe = await TerminalProbe.OpenShellAsync();

        probe.Session.Resize(new TerminalSize(100, 30, 8, 16));

        Assert.True(await probe.ShowsAsync(_ => Columns(probe) == (100, 30)), $"{Columns(probe)}");
    }

    [Fact]
    public async Task AClearedScreenKeepsOnlyTheCursorsRow()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type(PrintLines(3));
        Assert.True(await probe.ShowsLineAsync("tp-line-3"), probe.Screen());
        Assert.True(await probe.ShowsAsync(text => TerminalProbe.Lines(text).Count(line => line == "tp-line-3") == 1), probe.Screen());

        probe.Session.Clear();

        Assert.True(await probe.ShowsAsync(text => !text.Contains("tp-line-", StringComparison.Ordinal)), probe.Screen());
    }

    // The bundled host keeps its own copy of the screen and repaints from it on a resize, so the clear has to reach it
    // too (core ADR 0133, Clear).
    [Fact]
    public async Task ClearKeepsTheScreenClearAfterAResizeAndTheNextCommand()
    {
        Assert.SkipUnless(OperatingSystem.IsWindows(), "The pseudo console host keeps a screen only on Windows.");
        using var probe = await TerminalProbe.OpenShellAsync();
        Assert.True(BundledHostRuns(), "the shell runs on the bundled OpenConsole.exe");
        probe.Type(PrintLines(40));
        Assert.True(await probe.ShowsLineAsync("tp-line-40"), probe.Screen());

        probe.Session.Clear();
        Assert.True(await probe.ShowsAsync(text => !text.Contains("tp-line-", StringComparison.Ordinal)), probe.Screen());
        probe.Session.Resize(new TerminalSize(100, 30, 8, 16));
        await Task.Delay(1500, TestContext.Current.CancellationToken);
        probe.Type("echo tp-after\r");

        Assert.True(await probe.ShowsLineAsync("tp-after"), probe.Screen());
        Assert.DoesNotContain("tp-line-", probe.Screen(), StringComparison.Ordinal);
        Assert.DoesNotContain("tp-line-", await probe.Session.GetTextAsync(TerminalTextRange.Scrollback), StringComparison.Ordinal);
    }

    [Fact]
    public async Task AFindCountsEveryMatchInTheScrollback()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type(PrintLines(5));
        Assert.True(await probe.ShowsLineAsync("tp-line-5"), probe.Screen());

        var state = await probe.Session.SearchAsync("tp-line-");
        var first = probe.Session.SearchStep(older: true);

        Assert.True(state.Total >= 5, $"{state.Total}");
        Assert.NotNull(first);
    }

    [Fact]
    public async Task TheFindCountFollowsOutputWithoutAStep()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type("echo tp-count\r");
        Assert.True(await probe.ShowsLineAsync("tp-count"), probe.Screen());
        var searched = await probe.Session.SearchAsync("tp-count");

        probe.Type("echo tp-count\r");

        Assert.True(
            await probe.ShowsAsync(_ => probe.Session.SearchState().Total > searched.Total),
            $"{searched.Total} then {probe.Session.SearchState().Total}");
    }

    [Fact]
    public async Task AProgramsCopyArrivesOnlyWhileTheTerminalHasTheFocusAndTheAppTakesIt()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        // "tp-copied" in base64; the notification after it says the copy was read.
        var script = Script("copy.txt", $"{Osc("52;c;dHAtY29waWVk")}{Osc("9;tp-read")}");
        IReadOnlyList<TerminalEvent.ClipboardWrite> Copies() => [.. probe.Events.OfType<TerminalEvent.ClipboardWrite>()];
        Task<bool> Read(int times) => probe.ShowsAsync(
            _ => probe.Events.OfType<TerminalEvent.Notification>().Count() == times, TimeSpan.FromSeconds(60));

        probe.Session.SendFocus(true);
        probe.Type(script);
        Assert.True(await Read(1), probe.Screen());
        Assert.Empty(Copies());

        probe.Session.AcceptClipboardWrites(primary: false);
        probe.Session.SendFocus(false);
        probe.Type(script);
        Assert.True(await Read(2), probe.Screen());
        Assert.Empty(Copies());

        probe.Session.SendFocus(true);
        probe.Type(script);
        Assert.True(await Read(3), probe.Screen());
        Assert.Equal(new TerminalEvent.ClipboardWrite("tp-copied", Primary: false), Assert.Single(Copies()));
        Assert.Equal(new TerminalEvent.Notification(string.Empty, "tp-read"), probe.Events.OfType<TerminalEvent.Notification>().Last());
    }

    [Fact]
    public async Task AMarkedPromptIsJumpedToAndItsOutputSelected()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type("echo tp-ready\r");
        Assert.True(await probe.ShowsLineAsync("tp-ready"), probe.Screen());
        Assert.SkipWhen(probe.Session.HasPromptMarks, "The account's own shell marks its prompts.");
        Assert.False(probe.Session.SelectLastOutput());

        probe.Type(Script(
            "marks.txt",
            $"{Osc("133;A")}> {Osc("133;B")}run\r\n{Osc("133;C")}tp-out\r\n{Osc("133;D")}{Osc("133;A")}tp-marked\r\n"));
        Assert.True(await probe.ShowsLineAsync("tp-marked"), probe.Screen());

        Assert.True(probe.Session.HasPromptMarks);
        Assert.True(probe.Session.SelectLastOutput());
        Assert.Equal("tp-out", probe.Session.SelectionText()?.Trim());

        probe.Type(PrintLines(40));
        Assert.True(await probe.ShowsLineAsync("tp-line-40"), probe.Screen());
        probe.Session.Scroll(new TerminalScroll.Prompt(-1));
        Assert.True(await probe.ShowsAsync(text => TerminalProbe.Lines(text)[0] == "tp-marked"), probe.Screen());
    }

    [Fact]
    public async Task AReportedFolderIsNamedOnlyOnceItExistsHere()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        Assert.Null(probe.Session.LocalWorkingDirectory());

        probe.Type(Script("here.txt", $"{Osc($"7;{new Uri(_directory)}")}tp-moved\r\n"));
        Assert.True(await probe.ShowsLineAsync("tp-moved"), probe.Screen());
        Assert.Equal(Path.GetFullPath(_directory), Path.GetFullPath(probe.Session.LocalWorkingDirectory() ?? string.Empty), ignoreCase: true);

        probe.Type(Script("gone.txt", $"{Osc($"7;{new Uri(Path.Combine(_directory, "gone"))}")}tp-gone\r\n"));
        Assert.True(await probe.ShowsLineAsync("tp-gone"), probe.Screen());
        Assert.Null(probe.Session.LocalWorkingDirectory());
    }

    // The drag's first cell stays on its content while the view scrolls, as an autoscroll past the top does.
    [Fact]
    public async Task ADragKeepsItsStartThroughAScroll()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type(PrintLines(40));
        Assert.True(await probe.ShowsLineAsync("tp-line-40"), probe.Screen());

        probe.Session.BeginSelection(new TerminalCell(0, 0));
        Assert.True(probe.Session.ExtendSelection(new TerminalCell(5, 0), rectangle: false));
        var start = probe.Session.SelectionText();
        probe.Session.Scroll(new TerminalScroll.Delta(-10));
        Assert.True(probe.Session.ExtendSelection(new TerminalCell(0, 0), rectangle: false));
        Assert.True(probe.Session.EndSelection());
        var lines = probe.Session.SelectionText()?.Split('\n') ?? [];

        Assert.False(string.IsNullOrEmpty(start));
        Assert.True(lines.Length >= 11, string.Join("|", lines));
        Assert.Equal(start![..1], lines[^1].TrimEnd('\r'));
        Assert.False(probe.Session.ExtendSelection(new TerminalCell(0, 1), rectangle: false));
    }

    [Fact]
    public async Task SelectAllCopiesWhatTheScreenShows()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type("echo tp-select\r");
        Assert.True(await probe.ShowsLineAsync("tp-select"), probe.Screen());

        Assert.True(probe.Session.SelectAll());

        Assert.True(probe.Session.HasSelection);
        Assert.Contains("tp-select", probe.Session.SelectionText(), StringComparison.Ordinal);
        probe.Session.ClearSelection();
        Assert.False(probe.Session.HasSelection);
    }

    [Fact]
    public async Task ACellMapsToItsOffsetAndBack()
    {
        using var probe = await TerminalProbe.OpenShellAsync();
        probe.Type("echo tp-cell\r");
        Assert.True(await probe.ShowsLineAsync("tp-cell"), probe.Screen());
        var text = probe.Screen();
        var lines = TerminalProbe.Lines(text);
        var row = lines.ToList().IndexOf("tp-cell");

        var offset = probe.View.OffsetOfCell(0, row);
        var cell = offset is { } at ? probe.View.CellOfOffset(at) : null;

        Assert.NotNull(offset);
        Assert.Equal('t', text[offset!.Value]);
        Assert.Equal(new TerminalCellRect(0, row, 1, 1), cell);
        Assert.Equal(row, probe.View.LineAt(offset.Value));
        Assert.Single(probe.View.RangeRects(offset.Value, offset.Value + 7));
    }

    [Fact]
    public void TheFrameStructsKeepTheCoresLayout()
    {
        Assert.Equal(Unsafe.SizeOf<TpTermRow>(), Unsafe.SizeOf<TerminalFrameRow>());
        Assert.Equal(32, Unsafe.SizeOf<TerminalFrameRow>());
        Assert.Equal(Unsafe.SizeOf<TpTermCell>(), Unsafe.SizeOf<TerminalFrameCell>());
        Assert.Equal(20, Unsafe.SizeOf<TerminalFrameCell>());
        Assert.Equal(16, Unsafe.SizeOf<TpTermCellRect>());
    }

    [Fact]
    public async Task ASqliteFileOffersSqlite3AtOnce()
    {
        await using var database = await SqliteDatabase.CreateAsync();

        var offer = database.Session.TerminalClient;

        Assert.NotNull(offer);
        Assert.Equal(TerminalClientEngine.Sqlite, offer.Engine);
        Assert.Contains("sqlite3", offer.Names);
        Assert.Equal(TerminalRoute.Direct, offer.Route);
    }

    [Fact]
    public async Task ACancelledOpenStartsNoClient()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        using var cancelled = new CancellationTokenSource();
        await cancelled.CancelAsync();
        var root = Directory.CreateTempSubdirectory("tablepro-terminal-").FullName;
        try
        {
            var open = new TerminalClientOpen(TerminalProbe.Options(), ExistingProgram(), root, Confirmed: false);

            await Assert.ThrowsAnyAsync<OperationCanceledException>(
                () => database.Session.OpenClientTerminalAsync(open, () => { }, cancelled.Token));
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task AReadOnlyConnectionRefusesItsClientBeforeAnythingIsRead()
    {
        var folder = Directory.CreateTempSubdirectory("tablepro-terminal-").FullName;
        try
        {
            await using (var database = await SqliteDatabase.CreateAsync())
            {
                File.Copy(database.Path, Path.Combine(folder, "app.sqlite"));
            }

            var saved = await _core.Library.SaveAsync(
                new SavedConnection(
                    null, "app", "sqlite", string.Empty, 0, Path.Combine(folder, "app.sqlite"), string.Empty,
                    TlsSettings.Disabled, SafeMode.ReadOnly),
                ConnectionSecrets.None);
            await using var session = await _core.ConnectAsync(saved.Id!.Value, cancellationToken: TestContext.Current.CancellationToken);
            var open = new TerminalClientOpen(TerminalProbe.Options(), ExistingProgram(), folder, Confirmed: true);

            var error = await Assert.ThrowsAsync<TableProException>(
                () => session.OpenClientTerminalAsync(open, () => { }, TestContext.Current.CancellationToken));

            Assert.IsType<TerminalClientGate.Refuse>(session.TerminalClient?.Gate);
            Assert.Equal("terminal.read_only_connection", error.Code);
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    [Fact]
    public async Task ASweepOfAnEmptyRootRemovesNothing()
    {
        var root = Directory.CreateTempSubdirectory("tablepro-terminal-").FullName;
        try
        {
            Assert.Equal(0, await TerminalClients.SweepCredentialsAsync(root, TimeSpan.FromMinutes(1)));
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    private static string Osc(string body) => $"\u001b]{body}\u0007";

    // Printed from a file, so the shell's echo of the command holds none of the sequences, and written as it is, since
    // PowerShell breaks a line it prints at the window's width, sequences counted.
    private string Script(string name, string text)
    {
        var path = Path.Combine(_directory, name);
        File.WriteAllText(path, text);
        return OperatingSystem.IsWindows() ? $"[Console]::Write([IO.File]::ReadAllText('{path}'))\r" : $"cat '{path}'\r";
    }

    private static (int, int) Columns(TerminalProbe probe) =>
        probe.View.TryFetch(out var frame) ? (frame.Columns, frame.RowCount) : (0, 0);

    // A line at a time, so the shell's own echo of the command never reads as a printed line.
    private static string PrintLines(int count) => OperatingSystem.IsWindows()
        ? $"1..{count} | % {{ \"tp-line-$_\" }}\r"
        : $"i=1; while [ $i -le {count} ]; do echo tp-line-$i; i=$((i+1)); done\r";

    private static string ExistingProgram() => Environment.ProcessPath ?? throw new InvalidOperationException("no process path");

    private static bool BundledHostRuns()
    {
        var expected = Path.Combine(
            AppContext.BaseDirectory,
            System.Runtime.InteropServices.RuntimeInformation.OSArchitecture == System.Runtime.InteropServices.Architecture.Arm64 ? "arm64" : "x64",
            "OpenConsole.exe");
        return File.Exists(expected) && Process.GetProcessesByName("OpenConsole").Any(process =>
        {
            try
            {
                return string.Equals(process.MainModule?.FileName, expected, StringComparison.OrdinalIgnoreCase);
            }
            // Another test's host can end between the listing and the read.
            catch (Exception exception) when (exception is System.ComponentModel.Win32Exception or InvalidOperationException)
            {
                return false;
            }
            finally
            {
                process.Dispose();
            }
        });
    }
}
