using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

// Terminal tabs (windows/docs/decisions/0048-terminal-tabs.md), in the shell's class so they run one at a time.
public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheTerminalIsOffUntilTurnedOn(string theme)
    {
        using var app = AppSession.Launch(theme);
        OpenSample(app);

        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuNewQueryTab") is not null);
        Assert.Null(app.TryFind("MenuNewTerminalTab"));
        Keyboard.Type(VirtualKeyShort.ESCAPE);
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.OEM_3);
        // Nothing to wait for: the key must open nothing, so the check comes after the time a tab takes to show.
        Thread.Sleep(1500);
        Assert.Null(app.TryFind("TerminalView"));

        // With a connection open the rail holds Settings; the File menu reaches it from anywhere.
        app.Click(app.Find("FileMenu"), () => app.TryFindMenuItem("Settings") is not null);
        app.FindMenuItem("Settings").Patterns.Invoke.Pattern.Invoke();
        app.ShowSettingsPage("General");
        var terminal = app.Find("TerminalSwitch");
        Assert.Equal(ToggleState.Off, terminal.Patterns.Toggle.Pattern.ToggleState.Value);
        terminal.Patterns.Toggle.Pattern.Toggle();
        Assert.True(Retry.WhileFalse(
            () => File.ReadAllText(Path.Combine(app.DataFolder, "settings.json"))
                .Contains("\"terminalEnabled\": true", StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Find("TerminalCard").Patterns.ScrollItem.PatternOrDefault?.ScrollIntoView();
        terminal.Focus();
        app.Screenshot("380-settings-terminal");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ANewTerminalRunsTheShellAndReadsItsOutput(string theme)
    {
        using var app = LaunchWithTerminal(theme);
        OpenSample(app);

        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuNewTerminalTab") is { IsEnabled: true });
        app.Click(app.Find("MenuNewTerminalTab"), () => app.TryFind("TerminalView") is not null);
        var terminal = app.Find("TerminalView");
        Run(app, terminal, "echo tp-ok");

        Assert.True(Printed(terminal, "tp-ok"), ScreenText(terminal));
        app.Screenshot("381-terminal-shell");

        // Ctrl with the backquote key opens another on any layout, from inside a terminal too.
        var before = TerminalTabs(app);
        terminal.Focus();
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.OEM_3);
        Assert.True(Retry.WhileFalse(() => TerminalTabs(app) == before + 1, AppSession.Wait, throwOnTimeout: false).Success);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AnExitedShellOffersReopen(string theme)
    {
        using var app = LaunchWithTerminal(theme);
        OpenSample(app);
        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuNewTerminalTab") is { IsEnabled: true });
        app.Click(app.Find("MenuNewTerminalTab"), () => app.TryFind("TerminalView") is not null);
        var terminal = app.Find("TerminalView");
        Run(app, terminal, "echo tp-ready");
        Assert.True(Printed(terminal, "tp-ready"), ScreenText(terminal));

        Run(app, terminal, "exit");
        var reopen = app.Find("TerminalReopen");
        Assert.True(Retry.WhileFalse(() => reopen.IsEnabled, AppSession.Wait, throwOnTimeout: false).Success);
        app.Screenshot("382-terminal-exited");

        reopen.AsButton().Invoke();
        terminal = app.Find("TerminalView");
        Run(app, terminal, "echo tp-again");
        Assert.True(Printed(terminal, "tp-again"), ScreenText(terminal));
    }

    // Run file names the connection's client, and only while the terminal is on.
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheQueryMenuRunsTheFileInTheConnectionsClient(string theme)
    {
        using (var off = AppSession.Launch(theme))
        {
            OpenSample(off);
            off.Click(off.Find("QueryMenu"), () => off.TryFindMenuItem("Run statement at cursor") is not null);
            Assert.Null(off.TryFind("MenuRunFile"));
        }

        using var app = LaunchWithTerminal(theme);
        OpenSample(app);
        app.Click(app.Find("QueryMenu"), () => app.TryFind("MenuRunFile") is not null);

        Assert.Equal("Run file in sqlite3", app.Find("MenuRunFile").Name);
        app.Screenshot("383-terminal-run-file-menu");
    }

    // The menu's keys and letters stay the program's while a terminal has the keyboard.
    [Theory]
    [MemberData(nameof(Themes))]
    public void AltLettersAndCtrlWStayInTheTerminal(string theme)
    {
        using var app = LaunchWithTerminal(theme);
        OpenSample(app);
        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuNewTerminalTab") is { IsEnabled: true });
        app.Click(app.Find("MenuNewTerminalTab"), () => app.TryFind("TerminalView") is not null);
        var terminal = app.Find("TerminalView");
        Run(app, terminal, "echo tp-keys");
        Assert.True(Printed(terminal, "tp-keys"), ScreenText(terminal));
        var tabs = TerminalTabs(app);

        Keyboard.TypeSimultaneously(VirtualKeyShort.ALT, VirtualKeyShort.KEY_F);
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_W);
        // As above: what must not happen is checked once it would have.
        Thread.Sleep(1500);

        Assert.Null(app.TryFind("MenuNewQueryTab"));
        Assert.Equal(tabs, TerminalTabs(app));
        Assert.True(terminal.Properties.HasKeyboardFocus.ValueOrDefault);
    }

    // A shell that marks its prompts, copies through the terminal and reports its folder, as a prompt framework's does.
    [Theory]
    [MemberData(nameof(Themes))]
    public void AShellsPromptsCopyAndFolderReachTheApp(string theme)
    {
        using var app = LaunchWithTerminal(theme);
        OpenSample(app);
        var folder = Directory.CreateDirectory(Path.Combine(app.DataFolder, "notes")).FullName;
        File.WriteAllText(Path.Combine(folder, "here.txt"), "tp-here\r\n");
        var copied = Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes($"tp-copied-{theme}"));
        var marks = Path.Combine(app.DataFolder, "marks.txt");
        File.WriteAllText(
            marks,
            $"{Osc($"7;{new Uri(folder)}")}{Osc("133;A")}> {Osc("133;B")}run\r\n{Osc("133;C")}tp-out\r\n{Osc("133;D")}"
            + $"{Osc($"52;c;{copied}")}{Osc("133;A")}tp-marked\r\n");

        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuNewTerminalTab") is { IsEnabled: true });
        app.Click(app.Find("MenuNewTerminalTab"), () => app.TryFind("TerminalView") is not null);
        var terminal = app.Find("TerminalView");
        // Written as it is: PowerShell breaks a line it prints at the window's width, sequences counted.
        Run(app, terminal, $"[Console]::Write([IO.File]::ReadAllText('{marks}'))");
        Assert.True(Printed(terminal, "tp-marked"), ScreenText(terminal));

        app.RightClick(terminal, () => app.TryFind("TerminalPreviousPrompt") is not null);
        app.Screenshot("383-terminal-prompts");
        app.Find("TerminalSelectOutput").Patterns.Invoke.Pattern.Invoke();
        Assert.True(
            Retry.WhileFalse(
                () => terminal.Patterns.Text.Pattern.GetSelection().Any(range => range.GetText(-1).Contains("tp-out", StringComparison.Ordinal)),
                AppSession.Wait,
                throwOnTimeout: false).Success,
            ScreenText(terminal));

        // Pasted rather than read, so the text went through the clipboard as another app's paste takes it.
        app.Click(terminal, () => terminal.Properties.HasKeyboardFocus.ValueOrDefault);
        Keyboard.Type("echo ");
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_V);
        Assert.True(
            Retry.WhileFalse(
                () => ScreenText(terminal).Contains($"echo tp-copied-{theme}", StringComparison.Ordinal),
                AppSession.Wait,
                throwOnTimeout: false).Success,
            ScreenText(terminal));
        Keyboard.Type(VirtualKeyShort.RETURN);

        var tabs = TerminalTabs(app);
        terminal.Focus();
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.OEM_3);
        Assert.True(Retry.WhileFalse(() => TerminalTabs(app) == tabs + 1, AppSession.Wait, throwOnTimeout: false).Success);
        terminal = app.Find("TerminalView");
        Run(app, terminal, "type here.txt");
        Assert.True(Printed(terminal, "tp-here"), ScreenText(terminal));
    }

    private static string Osc(string body) => $"\u001b]{body}\u0007";

    private static AppSession LaunchWithTerminal(string theme)
    {
        var folder = AppSession.NewDataFolder(theme);
        File.WriteAllText(
            Path.Combine(folder, "settings.json"),
            $$"""{ "theme": "{{theme}}", "setupGuideSeen": true, "terminalEnabled": true }""");
        return AppSession.Relaunch(folder, theme);
    }

    // The text a screen reader reads, which is the screen the terminal drew.
    private static string ScreenText(AutomationElement terminal) =>
        terminal.Patterns.Text.Pattern.DocumentRange.GetText(-1);

    // A line of its own, apart from the command line that printed it. A login shell on a busy runner can take most of
    // a minute before it reads the line typed, as PowerShell does.
    private static bool Printed(AutomationElement terminal, string line) => Retry.WhileFalse(
        () => ScreenText(terminal).Split('\n').Any(row => row.TrimEnd() == line),
        TimeSpan.FromSeconds(60),
        throwOnTimeout: false).Success;

    private static void Run(AppSession app, AutomationElement terminal, string command)
    {
        app.Click(terminal, () => terminal.Properties.HasKeyboardFocus.ValueOrDefault);
        Assert.True(Retry.WhileFalse(
            () => ScreenText(terminal).Trim().Length > 0,
            AppSession.Wait,
            throwOnTimeout: false).Success, "the shell showed no prompt");
        Keyboard.Type(command);
        Keyboard.Type(VirtualKeyShort.RETURN);
    }

    // Only the selected tab's content is in the tree, so the strip's items are counted.
    private static int TerminalTabs(AppSession app) =>
        app.Window.FindAllDescendants(condition => condition.ByControlType(ControlType.TabItem)).Length;
}
