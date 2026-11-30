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

    public static string Subtitle(ApprovalItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        return Strings.Get((item.IsNew ? "SyncApprovalNew_" : "SyncApprovalChanged_") + item.Kind);
    }

    // Segoe Fluent Icons, as the Settings cards draw theirs.
    public static string Glyph(ApprovalRecordKind kind) => kind switch
    {
        ApprovalRecordKind.Connection or ApprovalRecordKind.TeamConnection => "\uE703",
        ApprovalRecordKind.SshProfile => "\uE756",
        ApprovalRecordKind.CredentialProfile => "\uE8D7",
        ApprovalRecordKind.Settings => "\uE713",
        _ => "\uE7C3",
    };

    public static string Intro(ApprovalIntro intro) => Strings.Get("SyncApprovalsIntro_" + intro);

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
            ApprovalValue.Lines lines => Strings.List(lines.Items.Select(Line)),
            _ => string.Empty,
        };
    }

    // One object of a list, every member with its name.
    public static string Line(IReadOnlyList<ApprovalMember> members)
    {
        ArgumentNullException.ThrowIfNull(members);
        return Strings.List(members.Select(member => Strings.Format(
            "SyncApprovalMember",
            member.Label is { } label ? Strings.Get("SyncApprovalLabel_" + label) : member.Key,
            Value(member.Value))));
    }

    public static string Word(ApprovalWord word) => Strings.Get("SyncApprovalWord_" + word);

    // What a screen reader reads for one value: its name and the change, never only the new value.
    public static string Spoken(ApprovalRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return row.From is { } from
            ? Strings.Format("SyncApprovalSpokenChange", Label(row), Value(from), Value(row.To))
            : Strings.Format("SyncApprovalMember", Label(row), Value(row.To));
    }
}
