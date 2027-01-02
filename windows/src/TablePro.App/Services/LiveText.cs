using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// Editing together in words (docs/decisions/0070-editing-a-query-together.md), as the macOS app's LiveQueryText.
internal static class LiveText
{
    public static string Status(LivePhase phase, IReadOnlyList<string> people) => phase switch
    {
        LivePhase.Together => Here(people),
        LivePhase.CatchingUp => Strings.Get("LiveJoining"),
        LivePhase.Offline => Strings.Get("LiveOffline"),
        LivePhase.WaitingForKey => Strings.Get("LiveWaitingForKey"),
        _ => Strings.Get("LiveStopped"),
    };

    public static string Here(IReadOnlyList<string> people)
    {
        ArgumentNullException.ThrowIfNull(people);
        return people switch
        {
            [] => Strings.Get("LiveNobody"),
            [var one] => Strings.Format("LiveOneHere", one),
            [var one, var two] => Strings.Format("LiveTwoHere", one, two),
            _ => Strings.Plural("LiveManyHere", people.Count - 1, people[0], people.Count - 1),
        };
    }

    public static string ComeAndGone(IReadOnlyList<string> joined, IReadOnlyList<string> left) => Strings.Sentences(
        joined.Count > 0 ? Strings.Format("LiveJoined", Strings.ListAnd(joined)) : null,
        left.Count > 0 ? Strings.Format("LiveLeft", Strings.ListAnd(left)) : null);

    public static string LooseTab(string query) => Strings.Format("LiveLooseTab", query);

    public static InfoBarSeverity Severity(LiveNotice notice) =>
        notice is LiveNotice.TextMoved or LiveNotice.ChangedWhileAway or LiveNotice.Unconfirmed
            ? InfoBarSeverity.Informational
            : InfoBarSeverity.Warning;

    public static (string Title, string Message) Notice(
        LiveNotice notice,
        string query,
        bool canStartOver,
        Func<string, string> nameOf) => notice switch
        {
            LiveNotice.Ended ended => (
                Strings.Get(ended.HadJoined ? "LiveStoppedTitle" : "LiveNotStartedTitle"),
                Why(ended.Code, ended.HadJoined, canStartOver)),
            LiveNotice.Stopped stopped => (
                Strings.Get(stopped.HadJoined ? "LiveStoppedTitle" : "LiveNotStartedTitle"),
                Why(stopped.Code, stopped.HadJoined, canStartOver)),
            LiveNotice.Conflict => (Strings.Format("LiveConflictTitle", query), Strings.Get("LiveConflictMessage")),
            LiveNotice.OlderKey => (Strings.Get("LiveOlderKeyTitle"), Strings.Get("LiveOlderKeyMessage")),
            LiveNotice.TextMoved => (
                Strings.Get("LiveTextMovedTitle"),
                Strings.Format("LiveTextMovedMessage", LooseTab(query))),
            LiveNotice.SendingStopped => (Strings.Get("LiveSendingStoppedTitle"), Strings.Get("LiveSendingStoppedMessage")),
            LiveNotice.TooLong => (Strings.Get("LiveTooLongTitle"), Strings.Get("LiveTooLongMessage")),
            LiveNotice.NotStored => (Strings.Get("LiveNotStoredTitle"), Strings.Get("LiveNotStoredMessage")),
            LiveNotice.ChangedWhileAway => (Strings.Get("LiveChangedAwayTitle"), Strings.Get("LiveChangedAwayMessage")),
            LiveNotice.Uncompared far => (
                Strings.Get("LiveUncomparedTitle"),
                Strings.Format("LiveUncomparedMessage", Strings.ListAnd([.. far.Accounts.Select(nameOf)]))),
            LiveNotice.Unconfirmed => (Strings.Get("LiveUnconfirmedTitle"), Strings.Get("LiveUnconfirmedMessage")),
            _ => throw new ArgumentOutOfRangeException(nameof(notice), notice, null),
        };

    public static string RunTitle(LiveRunWarning warning) => Strings.Get("LiveRunTitle_" + warning);

    public static string RunMessage(LiveRunWarning warning) =>
        Strings.Get(warning == LiveRunWarning.OlderKey ? "LiveOlderKeyMessage" : "LiveRunMessage_JustChanged");

    public static string Blocked(LiveTextBlock block) => Strings.Get("LiveKept_" + block);

    // The query's name may be gone with the vault, so it goes by its first line.
    public static string Title(UnsentLiveText kept)
    {
        ArgumentNullException.ThrowIfNull(kept);
        if (kept.Text is not { } text)
        {
            return Strings.Get("LiveKeptNewer");
        }

        var line = text.Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries).FirstOrDefault();
        return line is null ? Strings.Get("LiveKeptEmpty") : line.Length > 80 ? line[..80] : line;
    }

    private static string Why(string code, bool hadJoined, bool canStartOver)
    {
        var why = code switch
        {
            "sync.live.snapshot" => Strings.Get(canStartOver ? "LiveWhy_StartOver" : "LiveWhy_AskStartOver"),
            "sync.live.split" => Strings.Get("LiveWhy_Split"),
            "sync.live.full" => Strings.Get("LiveWhy_Full"),
            "sync.live.format" => Strings.Get("LiveWhy_Format"),
            "sync.live.needs_key" => Strings.Get("LiveWhy_NeedsKey"),
            "sync.live.old_key" => Strings.Get("LiveWhy_OldKey"),
            "sync.live.open_here" => Strings.Get("LiveWhy_OpenHere"),
            "sync.live.not_kept" => Strings.Get("LiveWhy_NotKept"),
            "sync.live.starting" => Strings.Get("LiveWhy_Starting"),
            "sync.live.behind" => Strings.Get("LiveWhy_Behind"),
            "sync.live.no_access" => Strings.Get("LiveKept_VaultLost"),
            "sync.live.gone" or "sync.not_found" => Strings.Get("LiveWhy_Gone"),
            "sync.live.refused" or "sync.vault_role_required" or "sync.not_allowed" => Strings.Get("LiveWhy_ReadOnly"),
            "live_text.too_long" => Strings.Get("LiveWhy_TooLong"),
            _ when code.StartsWith("sync.live.", StringComparison.Ordinal)
                || code.StartsWith("live_text.", StringComparison.Ordinal) => null,
            _ => SyncText.Code(code),
        };
        return Strings.Sentences(why, hadJoined || why is null ? Strings.Get("LiveStaysHere") : null);
    }
}
