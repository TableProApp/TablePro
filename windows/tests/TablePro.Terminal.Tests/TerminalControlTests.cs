using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.Interop;
using TablePro.Testing;

[assembly: CollectionBehavior(CollectionBehavior.CollectionPerAssembly)]

namespace TablePro.Terminal.Tests;

// The control on the account's shell in the shared WinUI window, read back the way a screen reader reads it.
public sealed class TerminalControlTests
{
    // On a busy runner PowerShell can take longer to start than the test waits for what it typed.
    private static readonly TimeSpan StartWait = TimeSpan.FromMinutes(2);
    private static readonly TimeSpan Wait = TimeSpan.FromSeconds(30);

    [Fact]
    public Task AShellsOutputIsDrawnAndReadThroughTheTextPattern() => WinUiApp.RunAsync(async () =>
    {
        var terminal = new TerminalControl();
        Show(terminal);
        try
        {
            for (var frame = 0; frame < 300 && !terminal.IsLoaded; frame++)
            {
                await WinUiApp.NextFrameAsync();
            }

            var session = await TerminalSession.OpenShellAsync(
                new TerminalOptions(terminal.CurrentSize(), terminal.CurrentTheme()), terminal.EventsPending);
            terminal.Attach(session);
            var peer = (ITextProvider)FrameworkElementAutomationPeer.CreatePeerForElement(terminal);
            await ReadsAsync("no prompt", AtPrompt, StartWait);
            Assert.True(session.WriteText("echo tp-ok\r"));
            await ReadsAsync("no output", Printed, Wait);
            Assert.True(terminal.FramesPresented > 0, "the control drew no frame");
            // The shell's next prompt can land between two frames, so both sides are read in this one.
            Assert.Equal(peer.DocumentRange.GetText(-1), terminal.View?.Text);
            session.Close();
            terminal.DetachSession();
            session.Dispose();

            async Task ReadsAsync(string missing, Func<string, bool> condition, TimeSpan timeout)
            {
                var read = string.Empty;
                var clock = System.Diagnostics.Stopwatch.StartNew();
                while (!condition(read) && clock.Elapsed < timeout)
                {
                    await WinUiApp.NextFrameAsync();
                    read = peer.DocumentRange.GetText(-1);
                }

                // What the core holds apart from what the control drew, so a failure says which side lost the output.
                var held = await session.GetTextAsync(TerminalTextRange.Viewport);
                Assert.True(
                    condition(read),
                    $"{missing}: read '{read}'; core '{held}'; frames {terminal.FramesPresented}; loaded {terminal.IsLoaded} "
                    + $"{terminal.ActualWidth}x{terminal.ActualHeight}; closed {session.IsClosed}; unhandled {string.Join("\n\n", WinUiApp.Unhandled)}");
            }
        }
        finally
        {
            terminal.Dispose();
            Clear();
        }
    });

    private static bool AtPrompt(string text) => text.Split('\n').Any(line => line.TrimEnd().EndsWith('>'));

    // A line of its own, apart from the command that printed it.
    private static bool Printed(string text) => text.Split('\n').Any(line => line.TrimEnd() == "tp-ok");

    private static void Show(UIElement element)
    {
        var host = new Grid { Background = (Brush)Application.Current.Resources["ApplicationPageBackgroundThemeBrush"] };
        host.Children.Add(element);
        WinUiApp.Window.Content = host;
    }

    private static void Clear() => WinUiApp.Window.Content = new Grid();
}
