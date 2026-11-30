using System.Globalization;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// TablePro Sync's states in words, worded as the macOS app's Sync pane words them.
internal static class SyncText
{
    public static string ProviderSummary(SyncProvider provider) => Strings.Get(provider == SyncProvider.TableProSync
        ? "SyncProviderTableProSyncSummary"
        : "SyncProviderOffSummary");

    public static string Status(SyncStatusKind kind) => Strings.Get("SyncStatus" + kind);

    // Segoe Fluent Icons, as the other Settings cards draw theirs.
    public static string Glyph(SyncStatusKind kind) => kind switch
    {
        SyncStatusKind.UpToDate => "",
        SyncStatusKind.Syncing or SyncStatusKind.Starting => "",
        SyncStatusKind.Waiting => "",
        SyncStatusKind.DownloadingOnly => "",
        SyncStatusKind.ChangesNeedApproval => WaitingGlyph,
        SyncStatusKind.NeedsApproval or SyncStatusKind.NeedsRecoveryKey => "",
        SyncStatusKind.Locked => "",
        SyncStatusKind.Off => "",
        _ => "",
    };

    public const string WaitingGlyph = "\uE7BA";

    public static string Waiting(SyncPane pane, SyncWaiting waiting)
    {
        ArgumentNullException.ThrowIfNull(pane);
        return waiting == SyncWaiting.Approvals
            ? Strings.Plural("SyncApprovalsWaiting", pane.WaitingApprovals, pane.WaitingApprovals)
            : Strings.Plural("SyncConflictsWaiting", pane.WaitingConflicts, pane.WaitingConflicts);
    }

    public static string WaitingLines(SyncPane pane, IReadOnlyList<SyncWaiting> waits) =>
        string.Join(Environment.NewLine, waits.Select(waiting => Waiting(pane, waiting)));

    // What the status card says under its title: why, else what waits and when this PC last synced.
    public static string Detail(SyncPane pane)
    {
        ArgumentNullException.ThrowIfNull(pane);
        if (pane.Problem is { } code)
        {
            return Code(code);
        }

        return pane.Status switch
        {
            SyncStatusKind.Locked when pane.LockCause is { } cause => LockMessage(cause),
            SyncStatusKind.NeedsApproval => Strings.Get("SyncNeedsApprovalDetail"),
            SyncStatusKind.NeedsRecoveryKey => Strings.Get("SyncNeedsRecoveryKeyDetail"),
            SyncStatusKind.ChangesNeedApproval => Lines(
                Strings.Plural("SyncChangesNeedApprovalDetail", pane.ChangesAwaitingApproval, pane.ChangesAwaitingApproval),
                WaitingLines(pane, pane.WaitsUnderTitle)),
            // A pass says nothing of its own, so what waits for the person shows in its place.
            SyncStatusKind.Starting or SyncStatusKind.Syncing => WaitingLines(pane, pane.WaitsUnderTitle),
            _ => Lines(
                WaitingLines(pane, pane.WaitsUnderTitle),
                pane.LastPass is { } last ? LastSynced(last, DateTimeOffset.Now) : Strings.Get("SyncNeverSynced")),
        };
    }

    private static string Lines(string first, string second) =>
        first.Length == 0 ? second : second.Length == 0 ? first : first + Environment.NewLine + second;

    // The time alone today, as the history pane shows a run of today.
    public static string LastSynced(DateTimeOffset at, DateTimeOffset now)
    {
        var local = at.ToLocalTime();
        var format = local.Date == now.ToLocalTime().Date ? "t" : "g";
        return Strings.Format("SyncLastSynced", local.ToString(format, CultureInfo.CurrentCulture));
    }

    public static string LockTitle(SyncLockCause cause) => Strings.Get("SyncLockTitle_" + cause);

    public static string LockMessage(SyncLockCause cause) => Strings.Get("SyncLockMessage_" + cause);

    public static string Policy(SyncServerPolicy policy) => Strings.Get("SyncPolicy_" + policy);

    public static string Refusal(SyncRefusal refusal) => Strings.Get("SyncRefusal_" + refusal);

    // What the upload needs before anything goes up.
    public static string KeysStep(UploadKeysStep step) => Strings.Get("SyncUploadKeys_" + step);

    // A code alone, as a status's problem carries it.
    public static string Code(string code) => Strings.Error(new CoreError(code, [code], code, null, null));
}
