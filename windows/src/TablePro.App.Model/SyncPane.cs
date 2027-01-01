using TablePro.Interop;

namespace TablePro.App.Model;

// A server switch that keeps something off TablePro Sync while this PC is signed in to it (core ADR 0051, Policies).
public enum SyncServerPolicy
{
    // No personal data at all; the team scopes and the account's keys go on.
    PersonalSyncOff,
    PasswordsOff,
    HistoryOff,
}

// A state stated at length above the provider, beyond the status.
public enum SyncNotice
{
    // Another account or server waits for Move my data or Start empty (core ADR 0054, Another account or server).
    NewIdentity,

    // Past the license's grace or after a lapse the server takes key objects only (core ADR 0051, Gates).
    UploadsPaused,

    // The organization requires TablePro Sync, and this PC waits for the person to review its first upload (core 0055).
    AwaitsUpload,

    // A company server's license ended and its grace runs on (core ADR 0046).
    Grace,
}

// What waits for the person beside the status, approvals first as the macOS pane lists them.
public enum SyncWaiting
{
    Approvals,

    // Team Library items this PC and a teammate both changed.
    Conflicts,
}

public enum SyncStatusKind
{
    Starting,
    UpToDate,

    // Everything else synced; Unsynced says what stays out and why.
    NotSynced,
    Syncing,
    Waiting,
    DownloadingOnly,

    // This PC waits for another device to approve it, or for the recovery key (core ADR 0056).
    NeedsApproval,

    // The account has no keys yet, so its recovery key is set up first.
    NeedsRecoveryKey,

    // Changes wait for the person's approval before they sync.
    ChangesNeedApproval,
    Locked,
    Off,
    Unavailable,
}

public sealed record SyncPaneInputs(
    SyncProvider Provider,
    // The core's answer for service_sync; null while the account is not open.
    FeatureAccess? Access,
    SyncStatus? Status,
    IReadOnlyList<SyncScopeStatus> Scopes,
    KeyState? Keys,
    CoreError? OpenFailure,
    // Another account or server waits for Move my data or Start empty, whatever the personal provider is.
    bool AwaitsAccountChoice = false,
    // What the organization's policy leaves this PC; null leaves every provider.
    PersonalSyncChoices? Choices = null,
    // A company server's license, null on tablepro.app (docs/decisions/0036-signing-in-to-a-company-server.md).
    ServerLicense? ServerLicense = null,
    // Team Library items this PC and the team both changed, which wait for the person to keep one side.
    int WaitingConflicts = 0);

// What Settings' Sync section shows, as the macOS app's SyncPaneLayout decides it for TablePro Sync, so the section's
// rules are tested without a window.
public sealed record SyncPane(
    bool OffersTableProSync,
    // The license gate's notice stands in place of the status (docs/decisions/0023).
    bool ShowsGate,
    SyncNotice? Notice,
    SyncStatusKind? Status,
    // The code that explains the status, which the page words.
    string? Problem,
    SyncLockCause? LockCause,
    DateTimeOffset? LastSynced,
    bool OffersSyncNow,
    bool ShowsCategories,
    IReadOnlyList<SyncServerPolicy> ServerPolicies,
    int ChangesAwaitingApproval = 0,
    // Records whose pulled values wait for the person, on any provider, Team Library's included.
    int WaitingApprovals = 0)
{
    // Only under a status that says the rest synced.
    public SyncUnsynced Unsynced { get; init; } = SyncUnsynced.None;

    // Gated as the Account keys page gates them.
    public bool OffersApproval => Status == SyncStatusKind.NeedsApproval
        || (Status == SyncStatusKind.Locked && LockCause is { } cause && AccountKeysPage.CanAskForApproval(cause));

    public bool OffersRecovery => Status == SyncStatusKind.NeedsApproval
        || (Status == SyncStatusKind.Locked && LockCause is { } cause && AccountKeysPage.CanRecover(cause));

    public bool OffersRecoveryKeySetup => Status == SyncStatusKind.NeedsRecoveryKey;

    public const string Feature = "service_sync";

    // One choice or none: the picker shows the organization's, takes no other and says it is managed, as on the Mac.
    public bool ProviderLocked { get; init; }

    // Uploads paused by a company server's license, not by the person's plan.
    public bool SelfHosted { get; init; }

    // Until when a company server in its grace takes changes; null when its license names no end.
    public DateTimeOffset? GraceEndsAt { get; init; }

    public int WaitingConflicts { get; init; }

    // The approvals that wait come from vaults, not from one Team Library.
    public bool InVaults { get; init; }

    // Review and Resolve show beside the status while anything waits, whatever the status says.
    public bool OffersReview => WaitingApprovals > 0;

    public bool OffersResolve => WaitingConflicts > 0;

    public IReadOnlyList<SyncWaiting> Waits => (WaitingApprovals > 0, WaitingConflicts > 0) switch
    {
        (true, true) => [SyncWaiting.Approvals, SyncWaiting.Conflicts],
        (true, false) => [SyncWaiting.Approvals],
        (false, true) => [SyncWaiting.Conflicts],
        _ => [],
    };

    // Up to date, or the rest synced, gives its place to the first of what waits.
    public bool WaitsInStatus => (Status is SyncStatusKind.UpToDate or SyncStatusKind.NotSynced) && Waits.Count > 0;

    // With no status, as with sync off and Team Library values waiting, what waits gets a card of its own.
    public bool ShowsWaitingCard => Status is null && Waits.Count > 0;

    // What the status or the card lists under its title, so what waits stays in sight while a pass runs.
    public IReadOnlyList<SyncWaiting> WaitsUnderTitle => Status switch
    {
        null or SyncStatusKind.UpToDate or SyncStatusKind.NotSynced => [.. Waits.Skip(1)],
        SyncStatusKind.ChangesNeedApproval => [.. Waits.Where(waiting => waiting != SyncWaiting.Approvals)],
        _ => Waits,
    };

    // Passwords on this server stay on this PC, so the switch has nothing to turn on.
    public bool PasswordsOffOnServer =>
        ServerPolicies.Contains(SyncServerPolicy.PasswordsOff)
        || ServerPolicies.Contains(SyncServerPolicy.PersonalSyncOff);

    // Shows what is in effect, as a setting a policy manages does; the stored choice comes back once the server allows it.
    public bool PasswordsSwitch(SyncSettings sync)
    {
        ArgumentNullException.ThrowIfNull(sync);
        return sync.Passwords && !PasswordsOffOnServer;
    }

    public static SyncPane For(SyncPaneInputs inputs)
    {
        ArgumentNullException.ThrowIfNull(inputs);
        var policies = PoliciesOf(inputs.Scopes);
        var refused = policies.Contains(SyncServerPolicy.PersonalSyncOff);
        var choices = inputs.Choices ?? PersonalSyncChoices.Unrestricted;
        // The server's switch takes TablePro Sync away as a new choice, and never moves a PC already on it.
        var allowed = choices.Providers.Contains(SyncProvider.TableProSync) && !refused;
        // Past the grace the service still serves pulls, so the provider stays and says so.
        var licensed = inputs.Access is FeatureAccess.Available or FeatureAccess.Expired;
        var selfHosted = inputs.ServerLicense is not null;
        if (inputs.Provider == SyncProvider.Off)
        {
            // The switches show before the first upload; another account's choice comes before a forced provider.
            var forced = choices.Forced == SyncProvider.TableProSync;
            SyncNotice? waiting = inputs.AwaitsAccountChoice
                ? SyncNotice.NewIdentity
                : forced && inputs.Access == FeatureAccess.Available && !refused ? SyncNotice.AwaitsUpload : null;
            return new SyncPane(
                allowed,
                forced && inputs.Access != FeatureAccess.Available,
                waiting,
                null,
                null,
                null,
                null,
                false,
                licensed && choices.Providers.Contains(SyncProvider.TableProSync),
                [],
                WaitingApprovals: Waiting(inputs))
            {
                ProviderLocked = choices.Locked,
                SelfHosted = selfHosted,
                WaitingConflicts = Math.Max(inputs.WaitingConflicts, 0),
            };
        }

        var newIdentity = inputs.Status?.Phase == SyncPhase.NewIdentity || inputs.AwaitsAccountChoice;
        var writable = inputs.Scopes.FirstOrDefault(scope => scope.Scope == "personal")?.Writable ?? true;
        var pullOnly = inputs.Status?.Phase == SyncPhase.PullOnly
            || inputs.Access == FeatureAccess.Expired
            || !writable;
        var grace = inputs.ServerLicense is { State: ServerLicenseState.Grace };
        SyncNotice? notice = newIdentity
            ? SyncNotice.NewIdentity
            : !licensed || refused ? null
            : pullOnly ? SyncNotice.UploadsPaused
            : grace ? SyncNotice.Grace
            : null;
        var live = licensed && !newIdentity && !refused;
        var (status, problem) = live ? StatusOf(inputs) : default;
        var rested = status is SyncStatusKind.UpToDate or SyncStatusKind.NotSynced or SyncStatusKind.ChangesNeedApproval;
        return new SyncPane(
            true,
            inputs.Access != FeatureAccess.Available,
            notice,
            status,
            problem,
            status == SyncStatusKind.Locked && inputs.Keys is KeyState.Locked locked ? locked.Cause : null,
            live ? inputs.Status?.LastSynced : null,
            live && status is not (SyncStatusKind.Syncing or SyncStatusKind.Starting),
            licensed,
            policies,
            status == SyncStatusKind.ChangesNeedApproval ? inputs.Status?.WaitingApprovals ?? 0 : 0,
            Waiting(inputs))
        {
            ProviderLocked = choices.Locked,
            SelfHosted = selfHosted,
            GraceEndsAt = notice == SyncNotice.Grace ? inputs.ServerLicense?.GraceEndsAt : null,
            WaitingConflicts = Math.Max(inputs.WaitingConflicts, 0),
            Unsynced = rested ? inputs.Status?.Unsynced ?? SyncUnsynced.None : SyncUnsynced.None,
        };
    }

    private static int Waiting(SyncPaneInputs inputs) => Math.Max(inputs.Status?.WaitingApprovals ?? 0, 0);

    // personal_sync off holds the history too, so it is the one notice then.
    public static IReadOnlyList<SyncServerPolicy> PoliciesOf(IReadOnlyList<SyncScopeStatus> scopes)
    {
        ArgumentNullException.ThrowIfNull(scopes);
        var personal = scopes.FirstOrDefault(scope => scope.Scope == "personal");
        var history = scopes.FirstOrDefault(scope => scope.Scope == "history");
        if (personal?.PersonalSync == false || history?.PersonalSync == false)
        {
            return [SyncServerPolicy.PersonalSyncOff];
        }

        var policies = new List<SyncServerPolicy>();
        if (personal?.PasswordSync == false)
        {
            policies.Add(SyncServerPolicy.PasswordsOff);
        }

        if (history?.HistorySync == false)
        {
            policies.Add(SyncServerPolicy.HistoryOff);
        }

        return policies;
    }

    private static (SyncStatusKind? Status, string? Problem) StatusOf(SyncPaneInputs inputs)
    {
        if (inputs.OpenFailure is { } failure)
        {
            return (SyncStatusKind.Unavailable, failure.Code);
        }

        // Opened once the account has read what this PC holds, so a launch shows it starting first.
        if (inputs.Status is not { } status)
        {
            return (SyncStatusKind.Starting, null);
        }

        if (status.Phase == SyncPhase.Syncing)
        {
            return (SyncStatusKind.Syncing, null);
        }

        switch (inputs.Keys)
        {
            case KeyState.Locked:
                return (SyncStatusKind.Locked, null);
            case KeyState.NeedsApproval:
                return (SyncStatusKind.NeedsApproval, null);
            case KeyState.NoKeys:
                return (SyncStatusKind.NeedsRecoveryKey, null);
            case KeyState.NoDeviceStore:
                return (SyncStatusKind.Unavailable, "sync.device_store.unavailable");
        }

        // A key store that has not answered yet is a wait the core retries on its own, never a failure.
        if (status.Problem == "sync.device_store.locked")
        {
            return (SyncStatusKind.Waiting, status.Problem);
        }

        // The core leaves a pass that failed for good at rest with its code.
        if (status.Phase is SyncPhase.Idle or SyncPhase.NeedsApproval
            && status.Problem is { } code
            && AfterFailedPass(code) is { } failed)
        {
            return (failed, code);
        }

        return status.Phase switch
        {
            SyncPhase.Idle when status.Unsynced.Total > 0 => (SyncStatusKind.NotSynced, null),
            SyncPhase.Idle => (SyncStatusKind.UpToDate, null),
            SyncPhase.Waiting => (SyncStatusKind.Waiting, status.Problem),
            SyncPhase.PullOnly => (SyncStatusKind.DownloadingOnly, null),
            SyncPhase.NeedsApproval => (SyncStatusKind.ChangesNeedApproval, null),
            SyncPhase.Off => (SyncStatusKind.Off, null),
            _ => (SyncStatusKind.Unavailable, status.Problem),
        };
    }

    // The core's scheduler tries the failures it can get past by itself again; any other waits for the person.
    private static SyncStatusKind? AfterFailedPass(string code) => code switch
    {
        "sync.cancelled" or "sync.adapter.unreadable" => null,
        "sync.network" or "sync.server" or "sync.rate_limited" or "sync.restore_check_unavailable"
            or "sync.state.busy" or "account.unreachable" => SyncStatusKind.Waiting,
        _ => SyncStatusKind.Unavailable,
    };
}

// What the upload dialog asks for before anything goes up (core ADR 0055, PersonalSyncProvider; 0056).
public enum UploadKeysStep
{
    SetUpRecoveryKey,
    ApproveThisPc,
    Locked,
    UpdateTablePro,
    NoDeviceStore,
}

public static class UploadKeys
{
    public static UploadKeysStep? StepFor(KeyState state) => state switch
    {
        KeyState.Approved => null,
        KeyState.NeedsApproval => UploadKeysStep.ApproveThisPc,
        KeyState.Locked { Cause: SyncLockCause.UpdateNeeded } => UploadKeysStep.UpdateTablePro,
        KeyState.Locked => UploadKeysStep.Locked,
        KeyState.NoDeviceStore => UploadKeysStep.NoDeviceStore,
        _ => UploadKeysStep.SetUpRecoveryKey,
    };
}
