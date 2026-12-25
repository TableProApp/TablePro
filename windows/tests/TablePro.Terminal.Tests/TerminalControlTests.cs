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
            // PowerShell can take over a minute to its first prompt on a busy runner, and loses what is typed before it.
            var read = await ReadUntilAsync(peer, Prompted, TimeSpan.FromMinutes(2));
            if (Prompted(read))
            {
                session.WriteText("echo tp-ok\r");
                read = await ReadUntilAsync(peer, Printed, TimeSpan.FromSeconds(60));
            }

            // What the core holds apart from what the control drew, so a failure says which side lost the output.
            var held = await session.GetTextAsync(TerminalTextRange.Viewport);
            Assert.True(
                Printed(read),
                $"read '{read}'; core '{held}'; frames {terminal.FramesPresented}; loaded {terminal.IsLoaded} "
                + $"{terminal.ActualWidth}x{terminal.ActualHeight}; closed {session.IsClosed}; unhandled {WinUiApp.Unhandled}");
            Assert.True(terminal.FramesPresented > 0, "the control drew no frame");
            // The shell's next prompt can land between two frames, so both sides are read in this one.
            Assert.Equal(peer.DocumentRange.GetText(-1), terminal.View?.Text);
            session.Close();
            terminal.DetachSession();
            session.Dispose();
        }
        finally
        {
            terminal.Dispose();
            Clear();
        }
    });

    private static async Task<string> ReadUntilAsync(ITextProvider peer, Func<string, bool> done, TimeSpan limit)
    {
        var clock = System.Diagnostics.Stopwatch.StartNew();
        var read = string.Empty;
        while (!done(read) && clock.Elapsed < limit)
        {
            await WinUiApp.NextFrameAsync();
            read = peer.DocumentRange.GetText(-1);
        }

        return read;
    }

    private static bool Prompted(string text) => text.Split('\n').Any(line => line.TrimEnd().EndsWith('>'));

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
