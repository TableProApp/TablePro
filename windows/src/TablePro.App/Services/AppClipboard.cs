using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using TablePro.Graphics;

namespace TablePro.App.Services;

// Copies from a menu item or a button with no status line beside it, where a copy that failed has to say so itself.
internal static class AppClipboard
{
    public static void Copy(string text, FrameworkElement at)
    {
        ArgumentNullException.ThrowIfNull(at);
        if (ClipboardText.TrySet(text))
        {
            return;
        }

        // Queued, so the menu the copy came from has closed before this opens.
        _ = at.DispatcherQueue.TryEnqueueUi(() => ShowFailure(at));
    }

    private static void ShowFailure(FrameworkElement at)
    {
        // A flyout has nowhere to open once its element left the window.
        if (!at.IsLoaded)
        {
            return;
        }

        var message = Strings.Get("GridCopyFailed");
        var text = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap, MaxWidth = 320 };
        AutomationProperties.SetAutomationId(text, "CopyFailed");
        new Flyout { Content = text }.ShowAt(at);
        // Narrator says it whether or not the flyout took the focus.
        (FrameworkElementAutomationPeer.FromElement(at) ?? FrameworkElementAutomationPeer.CreatePeerForElement(at))
            ?.RaiseNotificationEvent(
                AutomationNotificationKind.ActionAborted,
                AutomationNotificationProcessing.ImportantMostRecent,
                message,
                "TableProCopyFailed");
    }
}
