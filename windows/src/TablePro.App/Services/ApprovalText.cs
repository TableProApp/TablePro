using TablePro.App.Model;

namespace TablePro.App.Services;

// The changes waiting for approval in words, worded as the macOS app's SyncApprovalPresentation words them.
internal static class ApprovalText
{
    public static string Title(ApprovalItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return item.Title ?? Strings.Get("SyncApprovalUnnamed");
    }

    public static string Subtitle(ApprovalItem item, TeamVaultRow? vault)
    {
        ArgumentNullException.ThrowIfNull(item);
        var what = (item.IsNew ? "SyncApprovalNew_" : "SyncApprovalChanged_") + item.Kind;
        return vault is null ? Strings.Get(what) : Strings.Format(what + "InVault", vault.Title);
    }

    public static string Waiting(int count, bool inVaults) =>
        Strings.Plural(inVaults ? "SyncApprovalsWaitingInVaults" : "SyncApprovalsWaiting", count, count);

    // Segoe Fluent Icons, as the Settings cards draw theirs.
    public static string Glyph(ApprovalRecordKind kind) => kind == ApprovalRecordKind.TeamConnection ? "\uE703" : "\uE7C3";

    public static string Failure(ApprovalFailureKind kind) => Strings.Get("SyncApprovalFailure_" + kind);

    public static string Label(ApprovalRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        var label = row.Label is { } known ? Strings.Get("SyncApprovalLabel_" + known) : row.Key;
        return row.Member is { } member ? Strings.Format("SyncApprovalLabelMember", label, member) : label;
    }

    public static string Value(ApprovalValue value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return value switch
        {
            ApprovalValue.Text text => text.Value,
            ApprovalValue.Texts texts => Strings.List(texts.Values),
            ApprovalValue.Code code => code.Value,
            ApprovalValue.Word word => Word(word.Value),
            ApprovalValue.NotFromTeam unused => Strings.Format("SyncApprovalNotFromTeam", unused.Value),
            ApprovalValue.NotRecognized other => Strings.Format("SyncApprovalNotRecognized", other.Value),
            ApprovalValue.Refused refused => Refusal(refused.ErrorCode),
            ApprovalValue.Lines lines => Strings.List(lines.Items.Select(Line)),
            _ => string.Empty,
        };
    }

    // The value and, when nothing here uses it, that too.
    public static string Value(ApprovalValue value, ApprovalUnused? unused) =>
        unused is { } why ? Strings.Format("SyncApprovalUnused_" + why, Value(value)) : Value(value);

    public static string Value(ApprovalRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return row.Instead is { } own
            ? Strings.Format("SyncApprovalInstead", Value(row.To), Value(own))
            : Value(row.To, row.Unused);
    }

    // One object of a list, every member with its name.
    public static string Line(IReadOnlyList<ApprovalMember> members)
    {
        ArgumentNullException.ThrowIfNull(members);
        return Strings.List(members.Select(member => Strings.Format(
            "SyncApprovalMember",
            member.Label is { } label ? Strings.Get("SyncApprovalLabel_" + label) : member.Key,
            Value(member.Value, member.Unused))));
    }

    private static string Refusal(string code) =>
        Strings.Get("Error_" + code.Replace('.', '_')) is { Length: > 0 } text
            ? text
            : Strings.Get("SyncApprovalRefused");

    public static string Word(ApprovalWord word) => Strings.Get("SyncApprovalWord_" + word);

    // Why a row may not say all: two values that read alike seem to change nothing, and a part left out may matter.
    public static string? Note(ApprovalRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return row.ChangedOutOfSight ? Strings.Get("SyncApprovalOutOfSight")
            : row.LeavesOut ? Strings.Get("SyncApprovalLeavesOut")
            : null;
    }

    // What a screen reader reads for one value: its name and the change, never only the new value.
    public static string Spoken(ApprovalRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        var change = row.From is { } from
            ? Strings.Format("SyncApprovalSpokenChange", Label(row), Value(from), Value(row.To, row.Unused))
            : Strings.Format("SyncApprovalMember", Label(row), Value(row.To, row.Unused));
        return row.ChangedOutOfSight ? Strings.Format("SyncApprovalSpokenOutOfSight", change)
            : row.LeavesOut ? Strings.Format("SyncApprovalSpokenLeavesOut", change)
            : change;
    }
}
