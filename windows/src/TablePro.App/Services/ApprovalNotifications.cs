using System.Runtime.InteropServices;
using Microsoft.Windows.AppNotifications;
using Microsoft.Windows.AppNotifications.Builder;
using TablePro.Interop;

namespace TablePro.App.Services;

// A device asking for the account's keys while TablePro is away (core ADR 0109). It names the device and when it
// asked, never the words, and a click opens the request's approval on the End-to-end encryption page.
internal static class ApprovalNotifications
{
    public const string RequestArgument = "approvalRequest";

    private const string Group = "approvalRequests";

    // Raised on the UI thread with the request whose notification was clicked.
    public static event EventHandler<string>? ReviewRequested;

    public static bool Post(ApprovalRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        if (!FinishNotifications.AreAllowed)
        {
            return false;
        }

        var builder = new AppNotificationBuilder()
            .AddArgument(RequestArgument, request.Request)
            .AddText(Strings.Format("KeysApproveTitle", KeysText.DeviceName(request.DeviceName)))
            .AddText(Message(request))
            .SetTag(FinishNotifications.Cut(request.Request))
            .SetGroup(Group);
        if (KeysText.Platform(request.Platform) is { } platform)
        {
            builder.SetAttributionText(platform);
        }

        try
        {
            AppNotificationManager.Default.Show(builder.BuildNotification());
            return true;
        }
        catch (COMException exception)
        {
            CrashLog.Write(exception);
            return false;
        }
    }

    public static string Message(ApprovalRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        return Strings.Format("ApprovalRequestMessage", request.RequestedAt.LocalDateTime);
    }

    public static async Task RemoveAsync(string request)
    {
        if (!FinishNotifications.IsRegistered)
        {
            return;
        }

        try
        {
            await AppNotificationManager.Default.RemoveByTagAndGroupAsync(FinishNotifications.Cut(request), Group);
        }
        catch (COMException exception)
        {
            CrashLog.Write(exception);
        }
    }

    // The tag is the request's id, so what an earlier run left follows the list the first read gives.
    public static async Task<IReadOnlyList<string>> GetShownAsync()
    {
        if (!FinishNotifications.IsRegistered)
        {
            return [];
        }

        try
        {
            var shown = await AppNotificationManager.Default.GetAllAsync();
            return [.. shown.Where(shownOne => shownOne.Group == Group).Select(shownOne => shownOne.Tag)];
        }
        catch (COMException exception)
        {
            CrashLog.Write(exception);
            return [];
        }
    }

    internal static void Invoked(string request) => ReviewRequested?.Invoke(null, request);
}
