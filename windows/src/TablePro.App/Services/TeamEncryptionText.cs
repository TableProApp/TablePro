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
            TeamEncryptionLine.Stopped when row.Code == TeamProblems.RotationDue => Strings.Sentences(
                Strings.Get("TeamEncryption_Stopped"),
                Strings.Get("TeamEncryptionStoppedForKeyChange")),
            TeamEncryptionLine.Stopped => Strings.Sentences(
                Strings.Get("TeamEncryption_Stopped"),
                row.Code is { } code ? TeamText.Problem(code) : null,
                TeamProblems.WaitsForTheOwner(row.Code) ? null : Strings.Get("TeamEncryptionTriesAgain")),
            TeamEncryptionLine.NotFullyEncrypted => Strings.Sentences(
                Strings.Get("TeamEncryption_NotFullyEncrypted"),
                row.Code is { } code
                    ? TeamText.Problem(code)
                    : Strings.Plural("TeamEncryptionNotFully", row.WaitingItems, row.WaitingItems)),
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
    public static string Short(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        return team switch
        {
            { Encryption: null } => string.Empty,
            { Encryption.State: TeamEncryptionState.Sealed, WaitingItems: > 0 } =>
                Strings.Get("TeamEncryptionShortNotFully"),
            _ => Strings.Get("TeamEncryptionShort_" + team.Encryption.State),
        };
    }

    // What a key this computer can't use means for the edits to an encrypted library, after the key's own status.
    public static string? KeyHoldsEdits(TeamAccess? access) => access switch
    {
        TeamAccess.KeyStopped or TeamAccess.RotationBlocked => Strings.Get("TeamKeyHoldsEdits"),
        TeamAccess.CompareWords => Strings.Get("TeamKeyComparesFirst"),
        TeamAccess.KeyEnded or TeamAccess.UpdateNeeded => Strings.Get("TeamKeyEndedEdits"),
        _ => null,
    };

    public static string Notice(TeamLibraryNotice notice, int waitingItems, bool inVault = false)
    {
        var key = TeamLibraryNotices.TextKey(notice, inVault);
        return notice is TeamLibraryNotice.ItemsWaiting or TeamLibraryNotice.ItemsWaitingOwner
            ? Strings.Plural(key, waitingItems, waitingItems)
            : Strings.Get(key);
    }

    public static string? NoticeAction(TeamLibraryNoticeAction action) =>
        action == TeamLibraryNoticeAction.None ? null : Strings.Get("TeamLibraryNoticeAction_" + action);

    public static string Blocker(TeamEncryptionBlocker blocker, bool needsFirstKey)
    {
        ArgumentNullException.ThrowIfNull(blocker);
        return blocker switch
        {
            TeamEncryptionBlocker.NotHolder => Strings.Get(
                needsFirstKey ? "TeamBlocker_NoKeys" : "TeamBlocker_NotHolder"),
            TeamEncryptionBlocker.RotationDue => Strings.Get("TeamBlocker_RotationDue"),
            TeamEncryptionBlocker.StoppedDevice => Strings.Get("TeamBlocker_StoppedDevice"),
            TeamEncryptionBlocker.UnsentEdits unsent => Strings.Plural("TeamBlockerUnsentEdits", unsent.Count, unsent.Count),
            TeamEncryptionBlocker.OpenConflicts open => Strings.Plural("TeamBlockerOpenConflicts", open.Count, open.Count),
            TeamEncryptionBlocker.TooLarge large => Strings.Format(
                "TeamBlockerTooLarge",
                Strings.ListAnd([.. large.Items.Select(item => string.IsNullOrWhiteSpace(item.Name) ? item.Item.Id : item.Name)])),
            _ => Strings.Get("TeamBlocker_Unknown"),
        };
    }

    public static string Person(TeamPersonAtRisk person, TeamTurnOnFlow flow)
    {
        ArgumentNullException.ThrowIfNull(person);
        ArgumentNullException.ThrowIfNull(flow);
        var name = flow.NameOf(person);
        return person.IsSelf ? Strings.Format("TeamMemberYou", name) : name;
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

    public static string ItemName(string? name) =>
        string.IsNullOrWhiteSpace(name) ? Strings.Get("TeamDecisionUnnamed") : name;

    // "Host: db.example.com", saying so where a part that can hold a password is left out.
    public static string Fact(TeamShownFact fact)
    {
        ArgumentNullException.ThrowIfNull(fact);
        return Strings.Format(
            fact.PartHidden ? "TeamDecisionFactPart" : "TeamDecisionFact",
            TeamText.Field(fact.Field),
            fact.Value.Length == 0 ? Strings.Get("TeamValueNone") : fact.Value);
    }

    // The path stays as the record nests it, since this app has no words for every driver's fields.
    public static string Member(TeamMemberShown member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return TeamShownFacts.Of(member) is { } fact ? Fact(fact) : Strings.Format("TeamDecisionSecret", member.Path);
    }

    // "Query. Changed since this computer last read it."
    public static string ItemReason(TeamUndecidedItem item, bool overtaken)
    {
        ArgumentNullException.ThrowIfNull(item);
        return Strings.Sentences(
            item.Kind is { } kind
                ? Strings.Get("TeamItemKind_" + kind)
                : Strings.Format("TeamItemKindUnknown", item.KindName),
            overtaken ? Strings.Get("TeamDecisionOvertaken") : null,
            item.DestinationChanged ? Strings.Get("TeamDecisionDestinationChanged") : null,
            Strings.Format(TeamItemDecisions.ReasonKey(item), item.Id));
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
