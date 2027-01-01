using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// Team Library and the team keys in words, worded as the macOS app's team sheets word them.
internal static class TeamText
{
    public static string Team(string? name) => string.IsNullOrWhiteSpace(name) ? Strings.Get("KeysUnnamedTeam") : name;

    // "Changed by Ana, 23/11/2026", or when alone, or nothing until a pull names anyone.
    public static string Changed(string? by, DateTimeOffset? at) => (by, at) switch
    {
        ({ Length: > 0 } who, { } stamp) => Strings.Format("TeamChangedByAt", who, stamp.LocalDateTime),
        ({ Length: > 0 } who, null) => Strings.Format("TeamChangedBy", who),
        (_, { } stamp) => Strings.Format("TeamChangedAt", stamp.LocalDateTime),
        _ => string.Empty,
    };

    public static string Outcome(TeamPublishOutcome outcome)
    {
        ArgumentNullException.ThrowIfNull(outcome);
        return Strings.Sentences(
            Ended(outcome),
            outcome.LeftOut == 0 ? null : Strings.Plural("TeamPublishLeftOut", outcome.LeftOut, outcome.LeftOut));
    }

    private static string Ended(TeamPublishOutcome outcome) => outcome switch
    {
        TeamPublishOutcome.Unchanged => Strings.Get("TeamPublishUnchanged"),
        TeamPublishOutcome.Published published => Strings.Plural("TeamPublished", published.Edits, published.Edits),
        TeamPublishOutcome.PublishedWithoutPasswords left => SyncText.Code(left.Reason),
        TeamPublishOutcome.Conflicts conflicts => Strings.Plural("TeamPublishConflicts", conflicts.Count, conflicts.Count),
        TeamPublishOutcome.Queued queued => Strings.Sentences(
            queued.Code is { } code ? Waits(code) : null,
            Strings.Get("TeamPublishQueued")),
        TeamPublishOutcome.Waiting waiting => Strings.Sentences(
            Problem(waiting.Code),
            TeamProblems.SaysWhereEditsStay(waiting.Code) ? null : Strings.Get("TeamPublishKept")),
        TeamPublishOutcome.NeedsEncryption needs => Strings.Get(
            needs.CanTurnOn ? "Error_sync_team_library_encryption_off" : "TeamPublishAskOwnerToEncrypt"),
        TeamPublishOutcome.Failed failed => Problem(failed.Code),
        TeamPublishOutcome.NotWritable => Strings.Get("TeamNotWritable"),
        TeamPublishOutcome.NoVaultKey => Strings.Get("VaultPublishNoKey"),
        _ => Strings.Get("TeamSignedOut"),
    };

    // Null for a deletion that went through, whose rows are gone, and for one that shows as a conflict.
    public static (string Message, bool IsFailure)? Deletion(TeamPublishOutcome outcome)
    {
        ArgumentNullException.ThrowIfNull(outcome);
        return outcome switch
        {
            TeamPublishOutcome.Published or TeamPublishOutcome.PublishedWithoutPasswords or TeamPublishOutcome.Unchanged
                or TeamPublishOutcome.Conflicts or TeamPublishOutcome.Cancelled => null,
            TeamPublishOutcome.Queued queued => (Strings.Sentences(
                queued.Code is { } code ? Waits(code) : null,
                Strings.Get("TeamDeleteQueued")), false),
            TeamPublishOutcome.Waiting => (Outcome(outcome), false),
            TeamPublishOutcome.NotWritable => (Strings.Get("TeamDeleteNotWritable"), true),
            TeamPublishOutcome.SignedOut => (Strings.Get("TeamDeleteSignedOut"), true),
            _ => (Outcome(outcome), true),
        };
    }

    // A code as a team's problem, which some codes word differently elsewhere.
    public static string Problem(string code) =>
        TeamProblems.TextKey(code) is { } key ? Strings.Get(key) : SyncText.Code(code);

    // A code as why something waits that nobody has to try again.
    public static string Waits(string code) => TeamProblems.WaitKey(code) is { } key ? Strings.Get(key) : Problem(code);

    // An encryption call's failure, whose codes say what a team waits for and not what a publish left out.
    public static string Failure(CoreError error) =>
        TeamProblems.TextKey(error.Code) is { } key ? Strings.Get(key) : Strings.Error(error);

    // What a press on one of a key's buttons met. The code's own text speaks of edits, which no button here sends.
    public static string KeysFailure(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code == "sync.team_library.key_stopped" ? Strings.Get("TeamKeysKeyStopped") : Strings.Error(error);
    }

    public static string Unsent(UnsentTeamEdit edit)
    {
        ArgumentNullException.ThrowIfNull(edit);
        var name = TeamLibraryModel.Name(edit);
        return edit.State switch
        {
            UnsentTeamEditState.Conflict => Strings.Format("TeamUnsentConflict", name),
            UnsentTeamEditState.Refused => Strings.Format(
                "TeamUnsentRefused",
                name,
                edit.Code is { } code ? SyncText.Code(code) : Strings.Get("TeamRefusedUnknown")),
            _ => name,
        };
    }

    public static string ConflictTitle(TeamConflict conflict)
    {
        var name = TeamConflicts.Name(conflict) ?? conflict.Record.RecordId;
        return Strings.Format(TeamConflicts.TitleKey(conflict), name);
    }

    // A personal conflict names no team.
    public static string ConflictMessage(TeamConflict conflict, string? team) =>
        TeamConflicts.Personal(conflict)
            ? Strings.Get(TeamConflicts.MessageKey(conflict))
            : Strings.Format(TeamConflicts.MessageKey(conflict), Team(team));

    // A field's label where this app names it; the key as the record holds it otherwise.
    public static string Field(string field) => Strings.Get("TeamField_" + field) is { Length: > 0 } label
        ? label
        : SyncApprovalItems.Visible(field);

    public static string Value(string? value) => value switch
    {
        null => Strings.Get("TeamValueNone"),
        "true" => Strings.Get("TeamValueYes"),
        "false" => Strings.Get("TeamValueNo"),
        _ => value,
    };

    // Core ADR 0056's name for a secret, as the macOS app's Credentials to Rotate words it.
    public static string SecretName(string field) => field switch
    {
        "password" or "ssh_password" or "ssh_key_passphrase" or "ssh_totp_secret" or "ssl_key_passphrase" =>
            Strings.Get("TeamSecret_" + field),
        _ => Strings.Get("TeamSecret_other"),
    };

    // The owner's first publish to an encrypted team makes its keys first.
    public static bool CreatesKeys(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        return TeamLibraryModel.CreatesFirstKey(team);
    }

    public static string KeyStatus(TeamKeyStatus status) => Strings.Get("TeamKeyStatus_" + status);

    public static string MemberStatus(MemberKeyStatus status) => Strings.Get("TeamMemberStatus_" + status);

    public static string Role(TeamRole role) => Strings.Get("TeamRole_" + role);

    public static string MemberName(MemberKeys member)
    {
        ArgumentNullException.ThrowIfNull(member);
        var name = member.Name ?? member.Email ?? Strings.Get("KeysUnnamedTeammate");
        return member.IsSelf ? Strings.Format("TeamMemberYou", name) : name;
    }

    // Names both, since the dialog's title shows no email.
    public static string Renamed(ShownAs before, ShownAs now)
    {
        ArgumentNullException.ThrowIfNull(before);
        ArgumentNullException.ThrowIfNull(now);
        return Strings.Format("TeamComparedAs", FullName(before), FullName(now));
    }

    private static string FullName(ShownAs shown) => shown switch
    {
        { Name: { } name, Email: { } email } => $"{name} ({email})",
        _ => shown.Name ?? shown.Email ?? Strings.Get("KeysUnnamedTeammate"),
    };

    public static string Notice(TeamKeyNotice notice, MemberKeys? member)
    {
        ArgumentNullException.ThrowIfNull(notice);
        var name = member is null ? null : MemberName(member);
        return notice.Kind switch
        {
            TeamKeyNoticeKind.KeysChanged when member is { Status: MemberKeyStatus.WordsDiffer } =>
                Strings.Format("TeamNotice_WordsDiffer", name ?? string.Empty),
            TeamKeyNoticeKind.KeysChanged => Strings.Format("TeamNotice_KeysChanged", name ?? string.Empty),
            TeamKeyNoticeKind.RecoveryKeyReplaced => Strings.Format("TeamNotice_RecoveryKeyReplaced", name ?? string.Empty),
            TeamKeyNoticeKind.RestartHeld when name is not null => Strings.Format("TeamNotice_RestartHeld", name),
            TeamKeyNoticeKind.RestartHeld => Strings.Get("TeamNotice_RestartHeldStranger"),
            _ => Strings.Get("TeamNotice_" + notice.Kind),
        };
    }
}
