using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// A team's encryption in words (core ADR 0152). It names only what the core reports, never a promise about it.
internal static class TeamEncryptionText
{
    // The row on the Team keys page.
    public static string Describe(TeamEncryptionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        var line = row.Line switch
        {
            TeamEncryptionLine.NeedsAnswers => Strings.Plural("TeamEncryptionNeedsAnswers", row.Undecided, row.Undecided),
            TeamEncryptionLine.Stopped => Strings.Sentences(
                Strings.Get("TeamEncryption_Stopped"),
                row.Code is { } code ? TeamText.Problem(code) : null),
            _ => Strings.Get("TeamEncryption_" + row.Line),
        };
        var asks = row.Undecided > 0 && row.Line != TeamEncryptionLine.NeedsAnswers
            ? Strings.Plural("TeamEncryptionAsks", row.Undecided, row.Undecided)
            : null;
        var required = row.RequiredAfter is { } date
            ? Strings.Format(row.Overdue ? "TeamEncryptionOverdue" : "TeamEncryptionRequired", date.LocalDateTime)
            : null;
        return Strings.Sentences(line, asks, required);
    }

    public static string Progress((int Done, int Total) progress) =>
        Strings.Format("TeamEncryptionProgress", progress.Done, progress.Total);

    public static string Action(TeamEncryptionAction action) => Strings.Get("TeamEncryptionAction_" + action);

    // Beside a team's name in the lists; empty until the server said anything.
    public static string Short(TeamEncryption? encryption) =>
        encryption is null ? string.Empty : Strings.Get("TeamEncryptionShort_" + encryption.State);

    public static string Notice(TeamLibraryNotice notice) => Strings.Get("TeamLibraryNotice_" + notice);

    public static string? NoticeAction(TeamLibraryNoticeAction action) =>
        action == TeamLibraryNoticeAction.None ? null : Strings.Get("TeamLibraryNoticeAction_" + action);

    public static string Blocker(TeamEncryptionBlocker blocker, TeamTurnOnFlow flow)
    {
        ArgumentNullException.ThrowIfNull(blocker);
        ArgumentNullException.ThrowIfNull(flow);
        return blocker switch
        {
            TeamEncryptionBlocker.NotHolder => Strings.Get(
                flow.NeedsFirstKey ? "TeamBlocker_NoKeys" : "TeamBlocker_NotHolder"),
            TeamEncryptionBlocker.RotationDue => Strings.Get("TeamBlocker_RotationDue"),
            TeamEncryptionBlocker.StoppedDevice => Strings.Get("TeamBlocker_StoppedDevice"),
            TeamEncryptionBlocker.UnsentEdits unsent => Strings.Plural("TeamBlockerUnsentEdits", unsent.Count, unsent.Count),
            TeamEncryptionBlocker.OpenConflicts open => Strings.Plural("TeamBlockerOpenConflicts", open.Count, open.Count),
            TeamEncryptionBlocker.TooLarge large => Strings.Format(
                "TeamBlockerTooLarge",
                Strings.ListAnd([.. large.Items.Select(item => flow.NameOf(item) ?? item.Id)])),
            _ => Strings.Get("TeamBlocker_Unknown"),
        };
    }

    public static string Reason(TeamRiskReason reason) => Strings.Get("TeamRisk_" + reason);

    // "Studio, macOS, TablePro 0.88.0, last seen 12/20/2026", with what the server knows of it.
    public static string Device(TeamOldDevice device)
    {
        ArgumentNullException.ThrowIfNull(device);
        return Strings.List(new[]
        {
            KeysText.DeviceName(device.Name),
            KeysText.Platform(device.Platform),
            string.IsNullOrWhiteSpace(device.AppVersion) ? null : Strings.Format("TeamRiskAppVersion", device.AppVersion),
            device.LastSeen is { } seen ? Strings.Format("TeamRiskLastSeen", seen.LocalDateTime) : null,
        }.OfType<string>());
    }

    public static string ItemName(TeamUndecidedItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return string.IsNullOrWhiteSpace(item.Name) ? Strings.Get("TeamDecisionUnnamed") : item.Name;
    }

    // "Query. Changed since this computer last read it."
    public static string ItemReason(TeamUndecidedItem item, bool overtaken)
    {
        ArgumentNullException.ThrowIfNull(item);
        return Strings.Sentences(
            item.Kind is { } kind
                ? Strings.Get("TeamItemKind_" + kind)
                : Strings.Format("TeamItemKindUnknown", item.KindName),
            Strings.Get(overtaken ? "TeamDecisionOvertaken" : "TeamDecisionReason_" + item.Reason));
    }

    // The button says what the click does.
    public static string Apply(TeamItemDecisions decisions)
    {
        ArgumentNullException.ThrowIfNull(decisions);
        return (decisions.Keeps, decisions.Removes) switch
        {
            (0, 0) => Strings.Get("TeamDecisionApply"),
            (var keeps, 0) => Strings.Format("TeamDecisionApplyKeep", keeps),
            (0, var removes) => Strings.Format("TeamDecisionApplyRemove", removes),
            var (keeps, removes) => Strings.Format("TeamDecisionApplyBoth", keeps, removes),
        };
    }
}
