import Foundation
@testable import TablePro
import TableProFFI
import TableProSyncTransport
import Testing

struct SyncPaneLayoutTests {
    private static let everyProvider = PersonalSyncChoices(providers: [.off, .icloud, .tableproSync], forced: nil, locked: false)

    private static func engine(
        _ provider: SyncProviderTag?,
        _ phase: SyncPhaseTag = .idle,
        problem: String? = nil,
        lastSyncedMs: Int64? = nil,
        unsynced: UnsyncedInfo = .zero
    ) -> SyncStatusInfo {
        SyncStatusInfo(
            provider: provider,
            phase: phase,
            lastPassMs: nil,
            lastSyncedMs: lastSyncedMs,
            problem: problem,
            waitingApprovals: 0,
            conflicts: 0,
            held: 0,
            queuedChanges: 0,
            unsynced: unsynced
        )
    }

    private static func choices(_ providers: [SyncProviderTag]) -> PersonalSyncChoices {
        PersonalSyncChoices(providers: providers, forced: providers.count == 1 ? providers[0] : nil, locked: providers.count <= 1)
    }

    private static func layout(
        provider: SyncProviderSetting,
        choices: PersonalSyncChoices = everyProvider,
        iCloud: ProFeatureAccess = .available,
        service: ProFeatureAccess = .available,
        status: SyncStatus = .idle,
        engine: SyncStatusInfo? = nil,
        serverLicense: AccountServerLicense? = nil,
        waitingApprovals: Int = 0,
        waitingConflicts: Int = 0,
        unfinishedMoveBack: Bool = false,
        keys: KeyStateInfo? = nil,
        iCloudUnsynced: UnsyncedInfo? = nil
    ) -> SyncPaneLayout {
        SyncPaneLayout(SyncPaneInputs(
            provider: provider,
            choices: choices,
            iCloudAccess: iCloud,
            serviceAccess: service,
            iCloudStatus: status,
            engine: engine,
            serverLicense: serverLicense,
            waitingApprovals: waitingApprovals,
            waitingConflicts: waitingConflicts,
            unfinishedMoveBack: unfinishedMoveBack,
            keys: keys,
            iCloudUnsynced: iCloudUnsynced
        ))
    }

    // MARK: - Changes waiting for approval

    @Test("iCloud up to date with changes waiting: the status row names the count and offers Review")
    func approvalsReplaceUpToDateOnICloud() {
        let layout = Self.layout(provider: .iCloud, status: .idle, engine: Self.engine(.icloud), waitingApprovals: 3)
        #expect(layout.showsICloudStatus)
        #expect(layout.waitsInStatus)
        #expect(layout.offersReview)
        #expect(!layout.showsWaitingRow)
        #expect(layout.waitingApprovals == 3)
    }

    @Test("TablePro Sync up to date with changes waiting: the status row names the count, never Up to Date")
    func approvalsReplaceUpToDateOnService() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .needsApproval), waitingApprovals: 1)
        #expect(layout.serviceStatus == .upToDate)
        #expect(layout.waitsInStatus)
        #expect(layout.offersReview)
    }

    @Test("A pass or a problem keeps its own status line, and Review stays beside it")
    func approvalsBesideAnotherStatus() {
        let syncing = Self.layout(provider: .iCloud, status: .syncing, engine: Self.engine(.icloud), waitingApprovals: 2)
        #expect(!syncing.waitsInStatus)
        #expect(syncing.offersReview)
        #expect(!syncing.showsWaitingRow)

        let waiting = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .waiting(retryInMs: 1_000)), waitingApprovals: 2)
        #expect(waiting.serviceStatus == .waiting)
        #expect(!waiting.waitsInStatus)
        #expect(waiting.offersReview)
    }

    @Test("Sync off with Team Library values waiting: the count gets a row of its own")
    func approvalsRowWithSyncOff() {
        let layout = Self.layout(provider: .off, engine: Self.engine(.off, .needsApproval), waitingApprovals: 4)
        #expect(!layout.showsICloudStatus)
        #expect(layout.serviceStatus == nil)
        #expect(layout.showsWaitingRow)
        #expect(layout.offersReview)
    }

    @Test("Nothing waiting: no Review and no approvals row")
    func noApprovals() {
        let layout = Self.layout(provider: .iCloud, status: .idle, engine: Self.engine(.icloud))
        #expect(!layout.waitsInStatus)
        #expect(!layout.offersReview)
        #expect(!layout.offersResolve)
        #expect(!layout.showsWaitingRow)
        #expect(layout.waitingTitle == nil)
    }

    // MARK: - Team Library conflicts waiting

    // E2E F43: a conflict a pass found after a relaunch showed only in Manage Connections, under Up to Date.
    @Test("Up to date with Team Library conflicts waiting: the status row names them in place of Up to Date and offers Resolve")
    func conflictsReplaceUpToDate() {
        let service = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync), waitingConflicts: 1)
        #expect(service.serviceStatus == .upToDate)
        #expect(service.waitsInStatus)
        #expect(service.offersResolve)
        #expect(!service.offersReview)
        #expect(service.waitingTitle == TeamLibrarySyncDescription.waitingConflicts(1))
        #expect(service.waitingDetail == nil)

        let iCloud = Self.layout(provider: .iCloud, status: .idle, engine: Self.engine(.icloud), waitingConflicts: 2)
        #expect(iCloud.waitsInStatus)
        #expect(iCloud.waitingTitle == TeamLibrarySyncDescription.waitingConflicts(2))
    }

    @Test("Approvals and conflicts both waiting: approvals take the title, conflicts go under it, and both actions show")
    func approvalsAndConflictsTogether() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync), waitingApprovals: 3, waitingConflicts: 1)
        #expect(layout.waitsInStatus)
        #expect(layout.offersReview)
        #expect(layout.offersResolve)
        #expect(layout.waitingTitle == SyncApprovalPresentation.waitingLine(3))
        #expect(layout.waitingDetail == TeamLibrarySyncDescription.waitingConflicts(1))
    }

    @Test("A pass keeps its own status line, with the conflicts under it and Resolve beside it")
    func conflictsBesideAnotherStatus() {
        let syncing = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .syncing), waitingConflicts: 1)
        #expect(syncing.serviceStatus == .syncing)
        #expect(!syncing.waitsInStatus)
        #expect(syncing.offersResolve)
        #expect(syncing.waitingDetail == TeamLibrarySyncDescription.waitingConflicts(1))
    }

    @Test("Sync off with Team Library conflicts waiting: they get a row of their own")
    func conflictsRowWithSyncOff() {
        let layout = Self.layout(provider: .off, engine: Self.engine(.off), waitingConflicts: 1)
        #expect(layout.showsWaitingRow)
        #expect(layout.offersResolve)
        #expect(layout.waitingTitle == TeamLibrarySyncDescription.waitingConflicts(1))
        #expect(layout.waitingDetail == nil)
    }

    // MARK: - The picker and the organization

    @Test("With no profile the picker offers Off, iCloud and TablePro Sync, unlocked")
    func everyProviderOffered() {
        let layout = Self.layout(provider: .off)
        #expect(layout.options == [.off, .iCloud, .tableproSync])
        #expect(!layout.isPickerLocked)
        #expect(layout.managedNote == nil)
    }

    @Test("iCloud taken away by the organization: Off is locked, with no license gate, status or categories")
    func managedOff() {
        let layout = Self.layout(provider: .off, choices: Self.choices([.off]), status: .disabled(.managedPolicy))
        #expect(layout.options == [.off])
        #expect(layout.isPickerLocked)
        #expect(layout.managedNote == .forced(.off))
        #expect(layout.licenseGate == nil)
        #expect(!layout.showsICloudStatus)
        #expect(!layout.showsLastSynced)
        #expect(!layout.showsCategories)
    }

    @Test("A profile that leaves no provider locks the picker and says so")
    func noProviderLeft() {
        let layout = Self.layout(provider: .off, choices: Self.choices([]))
        #expect(layout.isPickerLocked)
        #expect(layout.managedNote == .noProvider)
        #expect(layout.options == [.off])
        #expect(!layout.showsCategories)
    }

    @Test("iCloud required by the organization: locked on, and the license gate still shows without a license")
    func managedICloud() {
        let licensed = Self.layout(provider: .iCloud, choices: Self.choices([.icloud]))
        let unlicensed = Self.layout(
            provider: .iCloud, choices: Self.choices([.icloud]), iCloud: .notIncluded, status: .disabled(.licenseRequired)
        )

        #expect(licensed.isPickerLocked && licensed.managedNote == .forced(.iCloud))
        #expect(licensed.showsICloudStatus && licensed.showsCategories)
        #expect(unlicensed.isPickerLocked && unlicensed.licenseGate == .iCloudSync)
    }

    @Test("Two providers left by the profile leave the choice to the person")
    func twoProvidersLeft() {
        let layout = Self.layout(
            provider: .iCloud,
            choices: PersonalSyncChoices(providers: [.icloud, .tableproSync], forced: nil, locked: false)
        )
        #expect(layout.options == [.iCloud, .tableproSync])
        #expect(!layout.isPickerLocked)
    }

    // MARK: - iCloud

    @Test("Unlicensed iCloud shows only the license gate, with nothing live")
    func unlicensedICloud() {
        let layout = Self.layout(provider: .iCloud, iCloud: .expired, status: .disabled(.licenseExpired))
        #expect(layout.licenseGate == .iCloudSync)
        #expect(!layout.showsICloudStatus)
        #expect(!layout.showsLastSynced)
        #expect(layout.iCloudNotice == nil)
    }

    @Test("Off with a licensed provider: the categories show so they can be chosen before the first upload")
    func offShowsCategories() {
        let layout = Self.layout(provider: .off, status: .disabled(.userDisabled))
        #expect(layout.licenseGate == nil)
        #expect(!layout.showsICloudStatus)
        #expect(!layout.showsLastSynced)
        #expect(layout.showsCategories)
    }

    @Test("Off with no provider licensed shows no categories")
    func offUnlicensed() {
        let layout = Self.layout(provider: .off, iCloud: .notIncluded, service: .signedOut)
        #expect(!layout.showsCategories)
    }

    @Test("iCloud on and idle: status, last synced with Sync Now, and the categories")
    func iCloudIdle() {
        let layout = Self.layout(provider: .iCloud)
        #expect(layout.iCloudNotice == nil)
        #expect(layout.showsICloudStatus)
        #expect(layout.showsLastSynced)
        #expect(layout.offersSyncNow)
        #expect(layout.showsCategories)
        #expect(layout.serviceStatus == nil)
    }

    @Test(
        "A failure that a retry can clear keeps the Status row and Sync Now",
        arguments: [SyncError.offline, .busy, .recordsRejected(count: 2), .pullNotSaved, .unexpected]
    )
    func nonBlockerError(error: SyncError) {
        let layout = Self.layout(provider: .iCloud, status: .error(error))
        #expect(layout.iCloudNotice == nil)
        #expect(layout.showsICloudStatus)
        #expect(layout.offersSyncNow)
    }

    @Test(
        "A blocker shows the notice instead of the Status row and drops Sync Now",
        arguments: [SyncBlocker.storageFull, .signedOut, .accountNotReady, .dataDeletedFromICloud, .appUpdateRequired]
    )
    func blockerShowsNotice(blocker: SyncBlocker) {
        let layout = Self.layout(provider: .iCloud, status: .error(.blocked(blocker)))
        #expect(layout.iCloudNotice != nil)
        #expect(!layout.showsICloudStatus)
        #expect(layout.showsLastSynced)
        #expect(!layout.offersSyncNow)
        #expect(layout.showsCategories)
    }

    @Test("While iCloud syncs the Status row stays")
    func iCloudSyncingKeepsStatus() {
        let layout = Self.layout(provider: .iCloud, status: .syncing)
        #expect(layout.showsICloudStatus)
        #expect(layout.offersSyncNow)
    }

    @Test("The engine's pull-only phase on iCloud says uploads are paused, not that sync failed")
    func iCloudPullOnly() {
        let layout = Self.layout(provider: .iCloud, status: .error(.unexpected), engine: Self.engine(.icloud, .pullOnly))
        #expect(layout.serviceNotice == .pullOnly(selfHosted: false))
        #expect(layout.iCloudNotice == nil)
        #expect(!layout.showsICloudStatus)
        #expect(!layout.offersSyncNow)
    }

    @Test("Each engine phase maps to the pane's own state on TablePro Sync")
    func servicePhases() {
        let phases: [(SyncPhaseTag, SyncServiceStatus?)] = [
            (.idle, .upToDate), (.syncing, .syncing), (.waiting(retryInMs: 500), .waiting), (.pullOnly, .downloadOnly),
            (.off, .off), (.unavailable, .unavailable), (.zoneRemoved, .unavailable), (.newIdentity, nil),
            (.needsApproval, .upToDate),
        ]
        for (phase, status) in phases {
            let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, phase))
            #expect(layout.serviceStatus == status, "\(phase)")
            #expect(layout.asksNewIdentity == (phase == .newIdentity), "\(phase)")
        }
    }

    @Test("A keychain that has not answered yet reads as a wait on TablePro Sync, whatever the phase says")
    func keychainWaitIsARetry() {
        for problem in ["sync.state.anchor_unsettled", "sync.device_store.locked"] {
            let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .unavailable, problem: problem))
            #expect(layout.serviceStatus == .waiting, "\(problem)")
        }
        let failed = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .unavailable, problem: "sync.server"))
        #expect(failed.serviceStatus == .unavailable)
    }

    @Test("A pass that failed never reads Up to Date: one the core tries again waits, any other is unavailable and says why")
    func failedPassIsNotUpToDate() {
        let retried = ["sync.network", "sync.server", "sync.rate_limited", "sync.state.busy", "account.unreachable"]
        for problem in retried {
            let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, problem: problem))
            #expect(layout.serviceStatus == .waiting, "\(problem)")
            #expect(layout.serviceProblem == nil, "\(problem)")
        }
        for problem in ["sync.signed_out", "sync.device_not_approved", "sync.feature_required", "sync.state.io"] {
            let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, problem: problem))
            #expect(layout.serviceStatus == .unavailable, "\(problem)")
            #expect(layout.serviceProblem == ProviderMoves.message(forCode: problem), "\(problem)")
        }
        for problem in ["sync.cancelled", "sync.adapter.unreadable"] {
            let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, problem: problem))
            #expect(layout.serviceStatus == .upToDate, "\(problem)")
        }
    }

    // Core ADR 0114, Capability: a server that lists no `sealed_records` takes none of this Mac's library.
    @Test("A server too old for this Mac's library says it needs an update, never that sync failed")
    func serverTooOldAsksForAnUpdate() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, problem: "sync.server_too_old"))

        #expect(layout.serviceStatus == .unavailable)
        #expect(layout.serviceProblem == ProviderMoves.message(forCode: "sync.server_too_old"))
        #expect(layout.serviceProblem != ProviderMoves.message(forCode: "sync.unimplemented"))
    }

    @Test("The prompt for another account says how many changes here were never uploaded")
    func newIdentityMessageCountsUnsent() {
        let plain = SyncNewIdentityNotice.message(nil)
        #expect(SyncNewIdentityNotice.message(NewIdentityPlanInfo(unsent: 0, account: "acct")) == plain)
        let counted = SyncNewIdentityNotice.message(NewIdentityPlanInfo(unsent: 3, account: "acct"))
        #expect(counted.hasPrefix(plain))
        #expect(counted.contains("3"))
    }

    @Test("An iCloud account switch asks Move my data or Start empty in place of the status")
    func iCloudNewIdentity() {
        let layout = Self.layout(provider: .iCloud, status: .error(.unexpected), engine: Self.engine(.icloud, .newIdentity))
        #expect(layout.asksNewIdentity)
        #expect(!layout.showsICloudStatus)
        #expect(!layout.offersSyncNow)
    }

    // MARK: - TablePro Sync

    @Test("TablePro Sync signed out shows its license gate and nothing live")
    func serviceSignedOut() {
        let layout = Self.layout(provider: .tableproSync, service: .signedOut, engine: Self.engine(.off))
        #expect(layout.licenseGate == .serviceSync)
        #expect(layout.serviceNotice == nil)
        #expect(layout.serviceStatus == nil)
        #expect(!layout.showsLastSynced)
    }

    // A license key's sign-in gets no personal scope, so nothing live shows, and the gate asks for the account's own.
    @Test("TablePro Sync under a license key's sign-in shows its gate, and a forced one waits for it")
    func serviceUnderALicenseKey() {
        let onService = Self.layout(provider: .tableproSync, service: .interactiveSignInRequired, engine: Self.engine(.tableproSync))
        let forced = Self.layout(provider: .off, choices: Self.choices([.tableproSync]), service: .interactiveSignInRequired)

        #expect(onService.licenseGate == .serviceSync)
        #expect(onService.serviceStatus == nil)
        #expect(!onService.offersSyncNow)
        #expect(forced.licenseGate == .serviceSync)
        #expect(forced.serviceNotice == nil)
    }

    @Test("A forced TablePro Sync leaves the Mac off until the person reviews its first upload")
    func forcedServiceAwaitsUpload() {
        let layout = Self.layout(provider: .off, choices: Self.choices([.tableproSync]), engine: Self.engine(.off))
        #expect(layout.serviceNotice == .awaitsUpload)
        #expect(layout.serviceStatus == nil)
        #expect(layout.licenseGate == nil)
        #expect(layout.managedNote == .forced(.tableproSync))
        #expect(layout.options == [.off, .tableproSync])
        #expect(layout.isPickerLocked)
    }

    @Test("A forced TablePro Sync keeps a Mac on iCloud there, stopped, until the person reviews the move from it")
    func forcedServiceAwaitsTheMoveFromICloud() {
        let disabled = SyncStatus.disabled(.managedPolicy)
        let layout = Self.layout(provider: .iCloud, choices: Self.choices([.tableproSync]), status: disabled)
        let signedOut = Self.layout(
            provider: .iCloud,
            choices: Self.choices([.tableproSync]),
            service: .signedOut,
            status: disabled
        )

        #expect(layout.serviceNotice == .awaitsMove)
        #expect(layout.iCloudNotice == nil)
        #expect(!layout.showsICloudStatus)
        #expect(layout.licenseGate == nil)
        #expect(layout.options == [.iCloud, .tableproSync])
        #expect(layout.isPickerLocked)
        #expect(signedOut.serviceNotice == nil)
        #expect(signedOut.licenseGate == .serviceSync)
    }

    @Test("A move back that stopped short is stated at the top in place of the service notices, on TablePro Sync only")
    func unfinishedMoveBack() {
        let unfinished = Self.layout(
            provider: .tableproSync,
            choices: Self.choices([.icloud]),
            engine: Self.engine(.tableproSync),
            unfinishedMoveBack: true
        )
        let onICloud = Self.layout(provider: .iCloud, unfinishedMoveBack: true)

        #expect(unfinished.showsUnfinishedMoveBack)
        #expect(unfinished.serviceNotice == nil)
        #expect(!onICloud.showsUnfinishedMoveBack)
    }

    @Test("A forced iCloud on a Mac on TablePro Sync asks for the move back")
    func forcedICloudAwaitsMoveBack() {
        let layout = Self.layout(provider: .tableproSync, choices: Self.choices([.icloud]), engine: Self.engine(.tableproSync))
        #expect(layout.serviceNotice == .awaitsMoveBack)
        #expect(layout.options == [.iCloud, .tableproSync])
        #expect(layout.isPickerLocked)
    }

    @Test("A forced TablePro Sync on a Mac that is not signed in says why it stays off")
    func forcedServiceSignedOut() {
        let layout = Self.layout(provider: .off, choices: Self.choices([.tableproSync]), service: .signedOut)
        #expect(layout.serviceNotice == nil)
        #expect(layout.licenseGate == .serviceSync)
    }

    @Test("On TablePro Sync and idle: status, last synced with Sync Now, and no notice")
    func serviceIdle() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync))
        #expect(layout.serviceNotice == nil)
        #expect(layout.serviceStatus == .upToDate)
        #expect(layout.showsLastSynced)
        #expect(layout.offersSyncNow)
        #expect(layout.licenseGate == nil)
        #expect(!layout.showsICloudStatus)
    }

    // E2E F21: relaunched with the server out of reach, a Mac said "Sync Is Unavailable" and "Last synced: Never".
    @Test("A launch with the server out of reach that never synced waits to retry and has never synced")
    func launchOfflineNeverSynced() {
        let engine = Self.engine(.tableproSync, .waiting(retryInMs: 2_000), problem: "sync.network")
        let layout = Self.layout(provider: .tableproSync, engine: engine)
        #expect(layout.serviceStatus == .waiting)
        #expect(layout.showsLastSynced)
        #expect(layout.lastSynced == nil)
    }

    @Test("A launch with the server out of reach after a sync waits to retry and shows the last sync the core kept")
    func launchOfflineAfterASync() {
        let engine = Self.engine(.tableproSync, .waiting(retryInMs: 2_000), problem: "sync.network", lastSyncedMs: 1_764_000_000_000)
        let layout = Self.layout(provider: .tableproSync, engine: engine)
        #expect(layout.serviceStatus == .waiting)
        #expect(layout.lastSynced == Date(timeIntervalSince1970: 1_764_000_000))
    }

    // E2E F21: for the first minute after a relaunch with the server paused, the pane said Sync Off and Never.
    @Test("On TablePro Sync before the engine opens: Connecting, never Sync Off, and no Last synced row to say Never")
    func launchBeforeTheEngineOpens() {
        let layout = Self.layout(provider: .tableproSync, engine: nil)
        #expect(layout.serviceStatus == .connecting)
        #expect(!layout.showsLastSynced)
        #expect(!layout.offersSyncNow)
        #expect(layout.serviceProblem == nil)

        let opened = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, lastSyncedMs: 1_764_000_000_000))
        #expect(opened.serviceStatus == .upToDate)
        #expect(opened.showsLastSynced)
        #expect(opened.lastSynced == Date(timeIntervalSince1970: 1_764_000_000))
    }

    @Test("A retry the core runs while the server stays out of reach still reads Waiting to Retry")
    func retryInFlightWaits() {
        let retrying = Self.engine(.tableproSync, .waiting(retryInMs: 0), problem: "sync.network", lastSyncedMs: 1_764_000_000_000)
        let layout = Self.layout(provider: .tableproSync, engine: retrying)
        #expect(layout.serviceStatus == .waiting)
        #expect(layout.lastSynced == Date(timeIntervalSince1970: 1_764_000_000))
    }

    @Test("Last synced follows the provider: the core's on TablePro Sync, the coordinator's on iCloud, none while off")
    func lastSyncedFollowsTheProvider() {
        var inputs = SyncPaneInputs(
            provider: .tableproSync,
            choices: Self.everyProvider,
            iCloudAccess: .available,
            serviceAccess: .available,
            iCloudStatus: .idle,
            engine: Self.engine(.tableproSync, lastSyncedMs: 1_764_000_000_000),
            serverLicense: nil
        )
        inputs.iCloudLastSynced = Date(timeIntervalSince1970: 1_700_000_000)
        #expect(SyncPaneLayout(inputs).lastSynced == Date(timeIntervalSince1970: 1_764_000_000))
        inputs.provider = .iCloud
        #expect(SyncPaneLayout(inputs).lastSynced == Date(timeIntervalSince1970: 1_700_000_000))
        inputs.provider = .off
        #expect(SyncPaneLayout(inputs).lastSynced == nil)
    }

    @Test("Past grace on a company server: uploads paused, downloads go on, the license gate offers the way back")
    func servicePastGraceSelfHosted() {
        let license = AccountServerLicense(seats: 5, isTrial: false, expiresAt: .distantPast, graceEndsAt: .distantPast, state: .lapsed)
        let layout = Self.layout(
            provider: .tableproSync, service: .expired, engine: Self.engine(.tableproSync, .pullOnly), serverLicense: license
        )
        #expect(layout.serviceNotice == .pullOnly(selfHosted: true))
        #expect(layout.serviceStatus == .downloadOnly)
        #expect(layout.showsLastSynced)
        #expect(layout.licenseGate == .serviceSync)
    }

    @Test("A lapsed plan reads pull-only from the engine even while the feature still answers")
    func servicePullOnlyFromTheEngine() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .pullOnly))
        #expect(layout.serviceNotice == .pullOnly(selfHosted: false))
    }

    @Test("Inside a company server's grace TablePro Sync still syncs, and says until when")
    func serviceInGrace() {
        let ends = Date(timeIntervalSince1970: 1_800_000_000)
        let license = AccountServerLicense(seats: 5, isTrial: false, expiresAt: .distantPast, graceEndsAt: ends, state: .grace)
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync), serverLicense: license)
        #expect(layout.serviceNotice == .grace(until: ends))
        #expect(layout.serviceStatus == .upToDate)
    }

    @Test("While TablePro Sync syncs there is no Sync Now")
    func serviceSyncing() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .syncing))
        #expect(layout.serviceStatus == .syncing)
        #expect(!layout.offersSyncNow)
    }

    @Test("Another TablePro account asks Move my data or Start empty in place of the status")
    func serviceNewIdentity() {
        let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .newIdentity))
        #expect(layout.asksNewIdentity)
        #expect(layout.serviceStatus == nil)
    }

    @Test("The iCloud data row shows only when the moves offer it")
    func iCloudDataRow() {
        var inputs = SyncPaneInputs(
            provider: .tableproSync,
            choices: Self.everyProvider,
            iCloudAccess: .available,
            serviceAccess: .available,
            iCloudStatus: .disabled(.userDisabled),
            engine: Self.engine(.tableproSync),
            serverLicense: nil
        )
        #expect(!SyncPaneLayout(inputs).offersICloudDataDeletion)
        inputs.offersICloudDataDeletion = true
        #expect(SyncPaneLayout(inputs).offersICloudDataDeletion)
    }

    // MARK: - The server's switches

    private static func scope(
        _ name: String,
        writable: Bool = true,
        personal: Bool? = true,
        passwords: Bool? = nil,
        history: Bool? = nil
    ) -> ScopeStatusInfo {
        ScopeStatusInfo(scope: name, writable: writable, personalSync: personal, passwordSync: passwords, historySync: history)
    }

    private static func layout(provider: SyncProviderSetting, scopes: [ScopeStatusInfo]) -> SyncPaneLayout {
        SyncPaneLayout(SyncPaneInputs(
            provider: provider,
            choices: everyProvider,
            iCloudAccess: .available,
            serviceAccess: .available,
            iCloudStatus: .disabled(.userDisabled),
            engine: engine(.tableproSync),
            serverLicense: nil,
            scopes: scopes
        ))
    }

    @Test("A server that keeps no personal data says so, stops the status, and leaves the provider where it is")
    func personalSyncOff() {
        let layout = Self.layout(provider: .tableproSync, scopes: [Self.scope("personal", personal: false)])
        #expect(layout.serverPolicies == [.personalSyncOff])
        #expect(layout.serviceStatus == nil)
        #expect(layout.serviceNotice == nil)
        #expect(layout.passwordsOffOnServer)
        #expect(layout.options.contains(.tableproSync))
    }

    @Test("A server that keeps no personal data is no new choice for a Mac on another provider")
    func personalSyncOffTakesTheChoiceAway() {
        let layout = Self.layout(provider: .iCloud, scopes: [Self.scope("personal", personal: false)])
        #expect(!layout.options.contains(.tableproSync))
        #expect(layout.serverPolicies.isEmpty)
    }

    @Test("Passwords and history off on the server are each said, and the status goes on")
    func passwordsAndHistoryOff() {
        let layout = Self.layout(provider: .tableproSync, scopes: [
            Self.scope("personal", passwords: false),
            Self.scope("history", history: false),
            Self.scope("team_A1", personal: nil, passwords: false),
        ])
        #expect(layout.serverPolicies == [.passwordsOff, .historyOff])
        #expect(layout.passwordsOffOnServer)
        #expect(layout.serviceStatus == .upToDate)
    }

    @Test("Every switch on, or no scopes read yet, says nothing")
    func switchesOnSayNothing() {
        for scopes in [[], [Self.scope("personal", passwords: true), Self.scope("history", history: true)]] {
            let layout = Self.layout(provider: .tableproSync, scopes: scopes)
            #expect(layout.serverPolicies.isEmpty)
            #expect(!layout.passwordsOffOnServer)
        }
    }

    @Test("A server that holds passwords back shows the switch off, and the stored choice shows again once it allows them")
    func passwordSwitchShowsTheServersHold() {
        var settings = SyncSettings.default
        settings.provider = .tableproSync
        let stored = settings

        for hold in [Self.scope("personal", passwords: false), Self.scope("personal", personal: false)] {
            let layout = Self.layout(provider: .tableproSync, scopes: [hold])
            #expect(layout.passwordsOffOnServer)
            #expect(!layout.passwordSwitch(settings))
        }
        #expect(settings == stored)
        #expect(settings.passwordSwitch(on: .tableproSync))

        let allowed = Self.layout(provider: .tableproSync, scopes: [Self.scope("personal", passwords: true)])
        #expect(allowed.passwordSwitch(settings))
        #expect(!allowed.passwordSwitch(settings.settingPasswords(false, on: .tableproSync)))
    }

    @Test("A personal scope the server keeps read-only is pull-only, as past grace")
    func readOnlyScopeIsPullOnly() {
        let layout = Self.layout(provider: .tableproSync, scopes: [Self.scope("personal", writable: false)])
        #expect(layout.serviceNotice == .pullOnly(selfHosted: false))
    }

    @Test("On TablePro Sync, What Syncs names query history, which has no switch, until the server keeps it")
    func historyShowsOnTableProSync() {
        #expect(Self.layout(provider: .tableproSync, scopes: [Self.scope("history", history: true)]).showsHistory)
        #expect(Self.layout(provider: .tableproSync, scopes: []).showsHistory)
        for scopes in [[Self.scope("history", history: false)], [Self.scope("personal", personal: false)]] {
            #expect(!Self.layout(provider: .tableproSync, scopes: scopes).showsHistory)
        }
        for provider in [SyncProviderSetting.iCloud, .off] {
            #expect(!Self.layout(provider: provider, scopes: []).showsHistory)
        }
    }

    @Test("The server's switches say nothing for a Mac on iCloud or off")
    func switchesOnlyForTableProSync() {
        for provider in [SyncProviderSetting.iCloud, .off] {
            let layout = Self.layout(provider: provider, scopes: [Self.scope("personal", passwords: false)])
            #expect(layout.serverPolicies.isEmpty)
        }
    }

    // MARK: - What stays out of sync (E2E 0114 O1)

    private static let refused = UnsyncedInfo(
        changedOnServer: 2, replacedKeys: 1, olderCopy: 0, unreadable: 0, other: 0, tooLarge: 1, refused: 0
    )

    @Test("Copies the pull refused take the place of Up to Date, each reason with its count, then who can look into it")
    func refusedCopiesAreNotUpToDate() {
        let cloud = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, unsynced: Self.refused))
        let license = AccountServerLicense(seats: 5, isTrial: false, expiresAt: .distantFuture, graceEndsAt: nil, state: .active)
        let company = Self.layout(
            provider: .tableproSync,
            engine: Self.engine(.tableproSync, unsynced: Self.refused),
            serverLicense: license
        )

        #expect(cloud.serviceStatus == .notSynced)
        #expect(cloud.offersSyncNow)
        #expect(!cloud.offersUpdateCheck)
        #expect(cloud.unsyncedLines == Self.refused.lines(selfHosted: false, restSynced: true))
        #expect(cloud.unsyncedLines.count == 6)
        #expect(cloud.unsyncedLines.last == String(localized: "Everything else is up to date."))
        #expect(cloud.unsyncedLines.contains(Self.security))
        #expect(!cloud.unsyncedLines.contains(Self.support))
        #expect(company.unsyncedLines.contains(Self.administrator))
        #expect(!company.unsyncedLines.contains(Self.security))
        #expect(cloud.statusDetail == cloud.unsyncedLines.joined(separator: "\n"))
    }

    private static let security = String(localized: "Report this to TablePro at security@tablepro.app.")
    private static let support = String(localized: "If this keeps happening, contact TablePro support at hello@tablepro.app.")
    private static let administrator = String(localized: "If this keeps happening, ask your administrator to check the server.")

    @Test("On tablepro.app what points at tampering goes to security, the rest to support; a company server asks its administrator")
    func eachCauseNamesWhoLooksIntoIt() {
        func lines(_ unsynced: UnsyncedInfo, selfHosted: Bool = false) -> [String] {
            unsynced.lines(selfHosted: selfHosted, restSynced: false)
        }
        let older = UnsyncedInfo(changedOnServer: 0, replacedKeys: 0, olderCopy: 1, unreadable: 0, other: 0, tooLarge: 0, refused: 0)
        let replaced = UnsyncedInfo(changedOnServer: 0, replacedKeys: 1, olderCopy: 0, unreadable: 0, other: 0, tooLarge: 0, refused: 0)
        let refused = UnsyncedInfo(changedOnServer: 0, replacedKeys: 0, olderCopy: 0, unreadable: 0, other: 0, tooLarge: 0, refused: 2)
        let both = UnsyncedInfo(changedOnServer: 1, replacedKeys: 0, olderCopy: 0, unreadable: 0, other: 1, tooLarge: 0, refused: 0)
        let unreadable = UnsyncedInfo(changedOnServer: 0, replacedKeys: 0, olderCopy: 0, unreadable: 1, other: 0, tooLarge: 1, refused: 0)

        #expect(lines(older).contains(Self.security))
        #expect(lines(replaced).contains(Self.security))
        #expect(!lines(refused).contains(Self.security))
        #expect(lines(refused).contains(Self.support))
        #expect(lines(both).contains(Self.security) && lines(both).contains(Self.support))
        #expect(lines(both, selfHosted: true).filter { $0 == Self.administrator }.count == 1)
        #expect(!lines(both, selfHosted: true).contains(Self.security))
        #expect(lines(replaced, selfHosted: true).contains(Self.administrator))
        #expect(![Self.security, Self.support, Self.administrator].contains { lines(unreadable).contains($0) })
    }

    @Test("Waiting values keep the title, and what stays out of sync joins the detail without saying the rest synced")
    func waitingValuesKeepTheTitleOverRefusedCopies() {
        let layout = Self.layout(
            provider: .tableproSync,
            engine: Self.engine(.tableproSync, .needsApproval, unsynced: Self.refused),
            waitingApprovals: 2
        )

        #expect(layout.serviceStatus == .notSynced)
        #expect(layout.waitsInStatus)
        #expect(layout.waitingTitle == SyncApprovalPresentation.waitingLine(2))
        #expect(layout.unsyncedLines == Self.refused.lines(selfHosted: false, restSynced: false))
        #expect(!layout.unsyncedLines.contains(String(localized: "Everything else is up to date.")))
    }

    @Test("A copy this version can't read offers the update, and a running pass shows no count")
    func unreadableCopiesOfferAnUpdate() {
        let unreadable = UnsyncedInfo(
            changedOnServer: 0, replacedKeys: 0, olderCopy: 0, unreadable: 1, other: 0, tooLarge: 0, refused: 0
        )
        let idle = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, unsynced: unreadable))
        let syncing = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .syncing, unsynced: unreadable))
        let stored = Self.layout(
            provider: .tableproSync,
            engine: Self.engine(.tableproSync, problem: "sync.adapter.unreadable", unsynced: unreadable)
        )

        #expect(idle.offersUpdateCheck)
        #expect(idle.unsyncedLines.first == String(localized: "1 item is in a form this version of TablePro can't read. Update TablePro to apply it."))
        #expect(syncing.serviceStatus == .syncing)
        #expect(syncing.unsyncedLines.isEmpty)
        #expect(stored.serviceStatus == .notSynced)
        #expect(stored.serviceProblem == nil)
    }

    @Test("On iCloud a record the store refused reads Some Changes Not Synced, not Up to Date")
    func iCloudRefusedRecordsAreNotUpToDate() {
        let unreadable = UnsyncedInfo(
            changedOnServer: 0, replacedKeys: 0, olderCopy: 0, unreadable: 2, other: 0, tooLarge: 0, refused: 0
        )
        let layout = Self.layout(provider: .iCloud, status: .idle, iCloudUnsynced: unreadable)
        let syncing = Self.layout(provider: .iCloud, status: .syncing, iCloudUnsynced: unreadable)

        #expect(layout.iCloudNotSynced)
        #expect(layout.offersUpdateCheck)
        #expect(layout.unsyncedLines == unreadable.lines(selfHosted: false, restSynced: true))
        #expect(!syncing.iCloudNotSynced)
    }

    // MARK: - Keys that keep personal data off this Mac (E2E 0114 O2)

    @Test("A Mac left out of a key change needs approval again, with Approve This Mac and the recovery key")
    func leftOutMacNeedsApprovalAgain() {
        let layout = Self.layout(
            provider: .tableproSync,
            engine: Self.engine(.tableproSync),
            keys: .locked(cause: .leftOutOfRotation)
        )

        #expect(layout.serviceStatus == .locked(.leftOutOfRotation))
        #expect(layout.serviceStatus?.title == String(localized: "Needs Approval Again"))
        #expect(layout.serviceStatus?.detail == AccountKeysText.lockMessage(.leftOutOfRotation))
        #expect(layout.keyActions == [.useRecoveryKey, .approveThisMac(request: nil)])
        #expect(layout.serviceStatus?.isWarning == true)
    }

    @Test("Each lock offers only the ways back End-to-End Encryption offers for it")
    func eachLockOffersItsWaysBack() {
        let expected: [LockCauseTag: [SyncKeyAction]] = [
            .leftOutOfRotation: [.useRecoveryKey, .approveThisMac(request: nil)],
            .unanchored: [.useRecoveryKey, .approveThisMac(request: nil)],
            .personalStopped: [.useRecoveryKey, .approveThisMac(request: nil)],
            .ownAccountReset: [.approveThisMac(request: nil)],
            .deviceRemoved: [],
            .accountEnded: [],
            .updateNeeded: []
        ]
        for (cause, actions) in expected {
            let layout = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync), keys: .locked(cause: cause))
            #expect(layout.serviceStatus == .locked(cause), "\(cause)")
            #expect(layout.keyActions == actions, "\(cause)")
        }
    }

    @Test("A Mac waiting for approval or a recovery key says so unless a pass runs; an approved one reads its phase")
    func keyStatesSpeakBeforeTheResting() {
        let waiting = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync), keys: .needsApproval(request: "R"))
        let keyless = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync), keys: .noKeys)
        let syncing = Self.layout(provider: .tableproSync, engine: Self.engine(.tableproSync, .syncing), keys: .noKeys)
        let approved = Self.layout(
            provider: .tableproSync,
            engine: Self.engine(.tableproSync),
            keys: .approved(av: 1, keyDevice: "D")
        )
        let iCloud = Self.layout(provider: .iCloud, status: .idle, keys: .locked(cause: .leftOutOfRotation))

        #expect(waiting.serviceStatus == .needsApproval)
        #expect(waiting.keyActions == [.useRecoveryKey, .approveThisMac(request: "R")])
        #expect(keyless.serviceStatus == .needsRecoveryKey)
        #expect(keyless.keyActions == [.setUpRecoveryKey])
        #expect(syncing.serviceStatus == .syncing)
        #expect(syncing.keyActions.isEmpty)
        #expect(approved.serviceStatus == .upToDate)
        #expect(approved.keyActions.isEmpty)
        #expect(iCloud.serviceStatus == nil)
        #expect(iCloud.keyActions.isEmpty)
    }


    @Test("The Welcome window names a key state that keeps personal data off a Mac on TablePro Sync, and nothing else")
    func welcomeNamesOnlyAKeyBlocker() {
        let service = Self.engine(.tableproSync)

        #expect(SyncPaneLayout.keyBlocker(engine: service, keys: .locked(cause: .leftOutOfRotation)) == .locked(.leftOutOfRotation))
        #expect(SyncPaneLayout.keyBlocker(engine: service, keys: .needsApproval(request: nil)) == .needsApproval)
        #expect(SyncPaneLayout.keyBlocker(engine: service, keys: .approved(av: 1, keyDevice: "D")) == nil)
        #expect(SyncPaneLayout.keyBlocker(engine: service, keys: .noDeviceStore) == nil)
        #expect(SyncPaneLayout.keyBlocker(engine: Self.engine(.icloud), keys: .locked(cause: .leftOutOfRotation)) == nil)
        #expect(SyncPaneLayout.keyBlocker(engine: nil, keys: .noKeys) == nil)
    }
}

extension UnsyncedInfo {
    static let zero = UnsyncedInfo(
        changedOnServer: 0, replacedKeys: 0, olderCopy: 0, unreadable: 0, other: 0, tooLarge: 0, refused: 0
    )
}
