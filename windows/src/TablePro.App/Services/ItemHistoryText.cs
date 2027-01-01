using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// A vault item's earlier versions in words.
internal static class ItemHistoryText
{
    // The name comes last and a device's in quotes, so neither reads as this computer's own line.
    public static string Writer(ItemVersion version)
    {
        ArgumentNullException.ThrowIfNull(version);
        var writer = version.WrittenBy is { } person
            ? Name(VaultText.Name(person))
            : Strings.Get("HistoryDeletedAccount");
        return version.ThisDevice ? Strings.Format("HistoryByThisComputer", writer)
            : version.DeviceName is { Length: > 0 } device ? Strings.Format("HistoryByDevice", Name(device), writer)
            : Strings.Format("HistoryBy", writer);
    }

    // When it was written, then what it is beside the vault's copy.
    public static string Detail(ItemVersion version, bool isCurrent)
    {
        ArgumentNullException.ThrowIfNull(version);
        return Strings.Sentences(
            Strings.Format("HistoryWhen", version.WrittenAt.LocalDateTime),
            version.State != ItemVersionState.Readable
                ? Strings.Get("HistoryState_" + version.State)
                : isCurrent ? Strings.Get("HistoryCurrent") : null);
    }

    public static string Kind(TeamItemKind kind) => Strings.Get("HistoryKind_" + kind);

    // Someone else typed it: what it hides shows, and it is cut short as the approval review's titles are.
    public static string Name(string? name) => SyncApprovalItems.Title(name) ?? Strings.Get("SyncApprovalUnnamed");

    public static string Name(TeamItem? item) => ItemVersions.Name(item) ?? Strings.Get("SyncApprovalUnnamed");

    public static string Vault(string? name) => SyncApprovalItems.Title(name) ?? TeamText.Team(null);

    // A row of the approval review, with the names this app has for what the review never asks about.
    public static ApprovalRow Row(ApprovalRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return row.Label is null && row.Id.LastIndexOf('/') == 0
            && Strings.Get("TeamField_" + row.Id[1..]) is { Length: > 0 } label
            ? row with { Key = label }
            : row;
    }

    public static string Failure(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code switch
        {
            "sync.network" => Strings.Get("HistoryNeedsNetwork"),
            "sync.not_found" => Strings.Get("HistoryNotFound"),
            "sync.license_expired" or "sync.feature_required" => Strings.Get("VaultError_NoChanges"),
            _ => TeamText.Failure(error),
        };
    }

    public static string RestoreFailure(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code switch
        {
            "sync.changed" => Strings.Get("HistoryRestoreChanged"),
            "sync.license_expired" or "sync.feature_required" => Strings.Get("HistoryRestorePlanEnded"),
            _ => Failure(error),
        };
    }

    public static string Restored(TeamPublishOutcome outcome) => outcome switch
    {
        TeamPublishOutcome.Unchanged => Strings.Get("HistoryAlreadyLikeThis"),
        TeamPublishOutcome.Published => Strings.Get("HistoryRestored"),
        TeamPublishOutcome.Queued => Strings.Get("HistoryRestoreQueued"),
        _ => TeamText.Outcome(outcome),
    };

    public static string Note(RestoreNote note) => Strings.Get("HistoryNote_" + note);

    public static string? StepButton(HistoryStep step) => step switch
    {
        HistoryStep.Review => Strings.Get("HistoryReviewButton"),
        HistoryStep.Conflict => Strings.Get("HistoryResolveButton"),
        HistoryStep.SignIn => Strings.Get("AccountSignIn"),
        HistoryStep.ApproveDevice => Strings.Get("HistoryApproveDevice"),
        _ => null,
    };
}
