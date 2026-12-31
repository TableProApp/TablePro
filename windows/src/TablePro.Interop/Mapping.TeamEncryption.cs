using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A team's encryption (core ADR 0152); times cross as milliseconds from the Unix epoch.
internal static partial class Mapping
{
    public static TeamEncryption Encryption(Native.TeamEncryptionTag encryption) => encryption switch
    {
        Native.TeamEncryptionTag.Off off => new TeamEncryption(TeamEncryptionState.Off, FromMilliseconds(off.RequiredAfterMs)),
        Native.TeamEncryptionTag.Sealing => new TeamEncryption(TeamEncryptionState.Sealing),
        Native.TeamEncryptionTag.Sealed => new TeamEncryption(TeamEncryptionState.Sealed),
        Native.TeamEncryptionTag.Undone => new TeamEncryption(TeamEncryptionState.Undone),
        Native.TeamEncryptionTag.ServerTooOld => new TeamEncryption(TeamEncryptionState.ServerTooOld),
        _ => new TeamEncryption(TeamEncryptionState.Unavailable),
    };

    public static TeamAccess? Access(Native.TeamAccessTag access) => access switch
    {
        Native.TeamAccessTag.Ready => TeamAccess.Ready,
        Native.TeamAccessTag.WaitingForConfirmation => TeamAccess.WaitingForConfirmation,
        Native.TeamAccessTag.NoTeamKey => TeamAccess.NoTeamKey,
        Native.TeamAccessTag.NoAccountKeys => TeamAccess.NoAccountKeys,
        Native.TeamAccessTag.SignInNeeded => TeamAccess.SignInNeeded,
        Native.TeamAccessTag.ApprovalNeeded => TeamAccess.ApprovalNeeded,
        Native.TeamAccessTag.RotationDue => TeamAccess.RotationDue,
        Native.TeamAccessTag.RestartHeld => TeamAccess.RestartHeld,
        Native.TeamAccessTag.KeyStopped => TeamAccess.KeyStopped,
        Native.TeamAccessTag.CompareWords => TeamAccess.CompareWords,
        Native.TeamAccessTag.KeyEnded => TeamAccess.KeyEnded,
        Native.TeamAccessTag.UpdateNeeded => TeamAccess.UpdateNeeded,
        Native.TeamAccessTag.RotationBlocked => TeamAccess.RotationBlocked,
        _ => null,
    };

    public static TeamNamedItem NamedItem(Native.TeamNamedItemInfo named) =>
        new(new TeamItemRef(Kind(named.Item.Kind), named.Item.Id), named.Name);

    public static TeamEncryptionReadiness Readiness(Native.TeamEncryptionReadinessInfo readiness) => new(
        Encryption(readiness.State).State,
        checked((int)readiness.Unsealed),
        [.. readiness.Blockers.Select(Blocker)],
        [.. readiness.People.Select(person => new TeamPersonAtRisk(
            person.Account,
            person.Name,
            person.Email,
            person.IsSelf,
            [.. person.Reasons.Select(Reason)],
            [.. person.Devices.Select(device => new TeamOldDevice(
                device.Device,
                device.Name,
                device.Platform,
                device.AppVersion,
                FromMilliseconds(device.LastSeenMs)))]))],
        readiness.SoleHolder);

    public static TeamConversion Conversion(Native.TeamConversionInfo conversion) => new(
        conversion.Phase switch
        {
            Native.TeamConversionPhaseTag.Converting => TeamConversionPhase.Converting,
            Native.TeamConversionPhaseTag.WaitingForDecisions => TeamConversionPhase.WaitingForDecisions,
            Native.TeamConversionPhaseTag.WaitingForNetwork => TeamConversionPhase.WaitingForNetwork,
            Native.TeamConversionPhaseTag.Failed => TeamConversionPhase.Failed,
            Native.TeamConversionPhaseTag.Done => TeamConversionPhase.Done,
            _ => TeamConversionPhase.Paused,
        },
        checked((int)conversion.Done),
        checked((int)conversion.Total),
        [.. conversion.Undecided.Select(Undecided)],
        (conversion.Phase as Native.TeamConversionPhaseTag.Failed)?.Code);

    public static TeamRestartPreview RestartPreview(Native.TeamRestartPreviewInfo preview) => new(
        checked((int)preview.LocalItems),
        checked((int)preview.NewerOnServer),
        checked((int)preview.OnlyOnServer));

    private static TeamEncryptionBlocker Blocker(Native.TeamEncryptionBlockerTag blocker) => blocker switch
    {
        Native.TeamEncryptionBlockerTag.NotHolder => new TeamEncryptionBlocker.NotHolder(),
        Native.TeamEncryptionBlockerTag.RotationDue => new TeamEncryptionBlocker.RotationDue(),
        Native.TeamEncryptionBlockerTag.StoppedDevice => new TeamEncryptionBlocker.StoppedDevice(),
        Native.TeamEncryptionBlockerTag.UnsentEdits unsent =>
            new TeamEncryptionBlocker.UnsentEdits(checked((int)unsent.Count)),
        Native.TeamEncryptionBlockerTag.OpenConflicts open =>
            new TeamEncryptionBlocker.OpenConflicts(checked((int)open.Count)),
        Native.TeamEncryptionBlockerTag.TooLarge large =>
            new TeamEncryptionBlocker.TooLarge([.. large.Items.Select(NamedItem)]),
        Native.TeamEncryptionBlockerTag.Unknown unknown => new TeamEncryptionBlocker.Unknown(unknown.Code),
        _ => new TeamEncryptionBlocker.Unknown(string.Empty),
    };

    private static TeamRiskReason Reason(Native.TeamRiskReasonTag reason) => reason switch
    {
        Native.TeamRiskReasonTag.NoKeys => TeamRiskReason.NoKeys,
        Native.TeamRiskReasonTag.NotConfirmed => TeamRiskReason.NotConfirmed,
        Native.TeamRiskReasonTag.LicenseKey => TeamRiskReason.LicenseKey,
        Native.TeamRiskReasonTag.OldApp => TeamRiskReason.OldApp,
        _ => TeamRiskReason.Unknown,
    };

    private static TeamUndecidedItem Undecided(Native.TeamUndecidedItemInfo item) => new(
        item.Kind is { } kind ? Kind(kind) : null,
        item.KindName,
        item.Id,
        item.Digest,
        item.Name,
        item.Connection is { } shown
            ? new TeamConnectionShown(
                shown.Engine,
                shown.Host,
                shown.Port,
                shown.Database,
                shown.Username,
                shown.SshHost,
                shown.TunnelCommand,
                shown.StartupCommands)
            : null,
        item.Query,
        [.. item.Others.Select(member => new TeamMemberShown(member.Path, member.Value))],
        item.Reason switch
        {
            Native.TeamUndecidedReasonTag.SameId => TeamUndecidedReason.SameId,
            Native.TeamUndecidedReasonTag.NotApplied => TeamUndecidedReason.NotApplied,
            Native.TeamUndecidedReasonTag.WaitingForApproval => TeamUndecidedReason.WaitingForApproval,
            Native.TeamUndecidedReasonTag.NewDestination => TeamUndecidedReason.NewDestination,
            Native.TeamUndecidedReasonTag.Changed => TeamUndecidedReason.Changed,
            Native.TeamUndecidedReasonTag.NoLocalCopy => TeamUndecidedReason.NoLocalCopy,
            Native.TeamUndecidedReasonTag.Unreadable => TeamUndecidedReason.Unreadable,
            Native.TeamUndecidedReasonTag.Refused => TeamUndecidedReason.Refused,
            _ => TeamUndecidedReason.NotOnThisDevice,
        },
        (item.Reason as Native.TeamUndecidedReasonTag.Refused)?.Code,
        item.DestinationChanged);

    private static DateTimeOffset? FromMilliseconds(long? milliseconds) =>
        milliseconds is { } at ? DateTimeOffset.FromUnixTimeMilliseconds(at) : null;
}
