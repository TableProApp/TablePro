import CloudKit
import Combine
import Foundation
import Observation
import os
import TableProConnectionLibrary
import TableProModels
import TableProSync
import TableProSyncTransport

@MainActor @Observable
final class IOSSyncCoordinator {
    typealias LibraryState = (connections: [DatabaseConnection], groups: [ConnectionGroup], tags: [ConnectionTag])

    private struct EditKey: Hashable {
        let type: SyncRecordType
        let id: String
    }

    /// A run that adopts a new account runs in full whatever it was admitted to, so the admission
    /// that settles it travels with its outcome.
    private struct RunResult {
        let admission: SyncAdmission
        let failure: SyncStepFailure?
    }

    private enum AccountCheck {
        case ready(isNewAccount: Bool)
        case failed(SyncStepFailure)
        case superseded
    }

    private enum RemoteApply: Equatable {
        case saved
        // Connections, groups and tags landed and records of these types did not, so only the token waits.
        case held(Set<SyncRecordType>)
        case notSaved
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "Sync")

    // Plus a kind for each field an older build pulled without reading. Projects and membership join only while a
    // pull reads them.
    static func readableRecordTypes(projectSyncWritable: Bool) -> Set<String> {
        Set([SyncRecordType.connection, .group, .tag, .favorite, .favoriteFolder].map(\.rawValue))
            .union(projectSyncWritable ? [SyncRecordType.project.rawValue] : [])
            .union([ConnectionSyncField.sshRouteContentKind])
            .union(SyncSchemaGate.membershipContentKinds(readsProjects: projectSyncWritable))
    }

    static var readableRecordTypes: Set<String> {
        readableRecordTypes(projectSyncWritable: SyncSchemaGate.isProjectSyncWritable)
    }

    static let membershipUploadedKey = "com.TablePro.sync.projectMembershipUploaded"

    private(set) var status: SyncStatus
    private(set) var lastSyncDate: Date?

    @ObservationIgnored let metadata: SyncMetadataStorage
    @ObservationIgnored private let recordCache: SyncRecordCache
    @ObservationIgnored private var sshFieldsReadFromCache: Set<UUID> = []
    @ObservationIgnored private let makeTransport: () -> any IOSSyncTransport
    @ObservationIgnored private let isEnabled: () -> Bool
    @ObservationIgnored private let schema: SyncWritableSchema
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let networkMonitor: SyncNetworkMonitor?
    @ObservationIgnored private var transport: (any IOSSyncTransport)?
    @ObservationIgnored private var debounceTask: Task<Void, Never>?
    @ObservationIgnored private var retryTask: Task<Void, Never>?
    @ObservationIgnored private var runningSync: Task<Void, Never>?

    /// Triggers that arrived while a run was in flight. One more run follows it rather than any of
    /// them cancelling it: a cancelled request reported itself as a failure.
    @ObservationIgnored private var pendingTriggers: [SyncTrigger] = []

    /// Failed runs in a row, which sets how far the next attempt is held back.
    @ObservationIgnored private var consecutiveFailures = 0

    /// When an upload held back by the last failure may be tried by a trigger that changes nothing.
    @ObservationIgnored private var nextAttempt: Date?

    /// The end of the wait CloudKit named on its last throttle. No automatic run starts before it.
    @ObservationIgnored private var throttledUntil: Date?

    /// Bumped whenever something other than a run decides the status, so a run that suspended
    /// across the network can tell its outcome is no longer the current answer.
    @ObservationIgnored private var statusGeneration = 0
    @ObservationIgnored private var editGenerations: [EditKey: Int] = [:]
    @ObservationIgnored private var accountChangeObservation: AnyCancellable?

    // A scene activation asks only for what other devices sent, so one download per interval answers every
    // activation in it. The same rule as the Mac's SyncCoordinator.
    nonisolated static let activationInterval: Duration = .seconds(60)
    @ObservationIgnored private let activationClock: any Clock<Duration>
    @ObservationIgnored private var activationCooldown: Task<Void, Never>?
    @ObservationIgnored private var activationHeld = false
    @ObservationIgnored private var activationAwaitsRun = false
    @ObservationIgnored private var downloadIsAheadInRun = false
    @ObservationIgnored private let pushChannel: SyncPushChannel

    // Each returns whether the merged list was saved; false holds the change token for a replay.
    @ObservationIgnored var onConnectionsChanged: (([DatabaseConnection]) -> Bool)?
    @ObservationIgnored var onGroupsChanged: (([ConnectionGroup]) -> Bool)?
    @ObservationIgnored var onTagsChanged: (([ConnectionTag]) -> Bool)?
    @ObservationIgnored var getCurrentState: (() -> LibraryState?)?
    @ObservationIgnored var unreadableCopies: () -> UnreadableCopies = { UnreadableCopies() }
    // Unread copies a pull deleted, removed with the merged lists saved after it, and ones it listed again, which a
    // removal still waiting from an earlier pull must leave.
    @ObservationIgnored var onUnreadableCopiesSettled: ((_ deleted: UnreadableCopies, _ listed: UnreadableCopies) -> Void)?
    @ObservationIgnored var getSavedQueries: (() -> SavedQueryContents?)?
    @ObservationIgnored var onSavedQueriesChanged: ((SavedQueryContents) -> Bool)?
    // Nil while the projects file is not loaded, which holds pulled projects the way unloaded saved queries are held.
    @ObservationIgnored var getProjects: (() -> [ConnectionProject]?)?
    @ObservationIgnored var onProjectsChanged: (([ConnectionProject]) -> Bool)?

    private static var recordCacheDirectory: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        return base.appendingPathComponent("TablePro/SyncRecordCache", isDirectory: true)
    }

    init(
        metadata: SyncMetadataStorage = SyncMetadataStorage(userDefaults: .standard),
        recordCache: SyncRecordCache = SyncRecordCache(
            directory: IOSSyncCoordinator.recordCacheDirectory,
            defaults: .standard
        ),
        makeTransport: @escaping () -> any IOSSyncTransport = { CloudKitSyncEngine() },
        isEnabled: @escaping () -> Bool = { AppPreferences.isCloudSyncEnabled },
        schema: SyncWritableSchema = .production,
        defaults: UserDefaults = .standard,
        notificationCenter: NotificationCenter = .default,
        networkMonitor: SyncNetworkMonitor? = SyncNetworkMonitor(),
        activationClock: any Clock<Duration> = ContinuousClock(),
        pushRegistrar: SyncPushRegistrar = .live
    ) {
        self.pushChannel = SyncPushChannel(registrar: pushRegistrar, metadata: metadata)
        self.metadata = metadata
        self.recordCache = recordCache
        self.makeTransport = makeTransport
        self.isEnabled = isEnabled
        self.schema = schema
        self.defaults = defaults
        self.networkMonitor = networkMonitor
        self.activationClock = activationClock
        self.status = isEnabled() ? metadata.zoneState.initialStatus : .disabled(.userDisabled)
        self.lastSyncDate = metadata.lastSyncDate
        accountChangeObservation = notificationCenter.publisher(for: .CKAccountChanged)
            .sink { @Sendable [weak self] _ in
                Task { @MainActor in
                    await self?.sync(.accountChange)
                }
            }
        networkMonitor?.start { [weak self] in
            Task { @MainActor in
                self?.networkDidReturn()
            }
        }
    }

    deinit {
        debounceTask?.cancel()
        retryTask?.cancel()
        activationCooldown?.cancel()
    }

    private func currentTransport() -> any IOSSyncTransport {
        if let transport { return transport }
        let created = makeTransport()
        transport = created
        return created
    }

    var hasCompletedFirstSync: Bool {
        lastSyncDate != nil
    }

    func accountStatus() async -> CKAccountStatus {
        do {
            return try await currentTransport().accountStatus()
        } catch {
            Self.logger.warning("iCloud account status unavailable: \(error.localizedDescription, privacy: .private)")
            return .couldNotDetermine
        }
    }

    // MARK: - Enable / Disable

    // At launch, from the app delegate: nothing registers while sync is off.
    func registerForPushesIfEnabled() {
        guard isEnabled() else { return }
        pushChannel.register()
    }

    func setEnabled(_ enabled: Bool) {
        resetRetryState()
        guard enabled else {
            debounceTask?.cancel()
            debounceTask = nil
            pendingTriggers = []
            endActivationHold()
            pushChannel.unregister()
            metadata.lastSyncDate = nil
            lastSyncDate = nil
            decide(.disabled(.userDisabled))
            return
        }
        /// Turning sync on is the person's choice to upload, into a removed zone too.
        if metadata.zoneState == .removed {
            prepareFullUpload()
        }
        decide(.idle)
        pushChannel.forgetSubscription()
        registerForPushesIfEnabled()
        Task { await sync(.userRequest) }
    }

    /// The person's answer after TablePro's data was removed from iCloud: upload everything this
    /// device holds again. Never done on a trigger, which is Apple's guidance for a purged zone.
    func uploadAgain() async {
        /// The notice, and its button, stay on screen during an automatic check of the zone, so the
        /// person's answer waits for that check rather than being dropped.
        await runningSync?.value
        guard status.error == .blocked(.dataDeletedFromICloud) else { return }
        prepareFullUpload()
        resetRetryState()
        decide(.idle)
        await sync(.userRequest)
    }

    private func prepareFullUpload() {
        pushChannel.forgetSubscription()
        metadata.saveToken(nil)
        metadata.zoneState = .unknown
        dropRecordCache()
        markAllLocalDataDirty()
    }

    // MARK: - Sync

    /// Runs as much of a sync as `trigger` is admitted to, given how the last run ended. A trigger
    /// that arrives while a run is in flight queues one more run and waits for both.
    func sync(_ trigger: SyncTrigger = .userRequest) async {
        guard isEnabled() else {
            if status != .disabled(.userDisabled) {
                decide(.disabled(.userDisabled))
            }
            return
        }
        if let runningSync {
            // The download still ahead in this run brings what a notice announced.
            let coveredByRun = trigger == .remoteChange && downloadIsAheadInRun
            if !coveredByRun, !pendingTriggers.contains(trigger) {
                pendingTriggers.append(trigger)
            }
            await runningSync.value
            return
        }
        let task = Task { await runThenPending(trigger) }
        runningSync = task
        await task.value
    }

    // The scene's entry point. A background refresh and every other trigger call `sync(_:)` and are never held.
    func syncOnSceneActivation() async {
        if let runningSync {
            // A run whose download has not started brings what the activation asks for.
            guard !downloadIsAheadInRun else { return }
            activationAwaitsRun = true
            await runningSync.value
            return
        }
        if activationCooldown != nil {
            activationHeld = true
            return
        }
        await sync(.activation)
    }

    var isHoldingActivations: Bool {
        activationCooldown != nil
    }

    // After a download, activations wait for the interval to end and then run once, so a change made on
    // another device still arrives.
    private func startActivationCooldown() {
        activationCooldown?.cancel()
        activationHeld = false
        let clock = activationClock
        activationCooldown = Task { [weak self] in
            do {
                try await clock.sleep(for: Self.activationInterval)
            } catch {
                return
            }
            // A newer download may have replaced this hold after the sleep ended.
            guard !Task.isCancelled, let self else { return }
            activationCooldown = nil
            guard activationHeld else { return }
            activationHeld = false
            await syncOnSceneActivation()
        }
    }

    private func endActivationHold() {
        activationCooldown?.cancel()
        activationCooldown = nil
        activationHeld = false
        activationAwaitsRun = false
    }

    private func runThenPending(_ trigger: SyncTrigger) async {
        var next: SyncTrigger? = trigger
        while let current = next {
            await run(current)
            next = takePendingTrigger()
        }
        runningSync = nil
    }

    private func run(_ trigger: SyncTrigger) async {
        guard isEnabled() else {
            if status != .disabled(.userDisabled) {
                decide(.disabled(.userDisabled))
            }
            return
        }
        guard getCurrentState?() != nil else {
            Self.logger.info("Sync skipped: the library has not loaded")
            return
        }
        let previousError = status.error
        let admission = SyncAdmission.decide(
            for: trigger,
            after: previousError,
            nextAttempt: nextAttempt,
            throttledUntil: throttledUntil
        )
        guard admission != .none else {
            Self.logger.info("Sync held back for \(String(describing: trigger), privacy: .public)")
            return
        }

        let generation = statusGeneration
        /// A standing condition stays on screen through the automatic runs that check on it, so the
        /// notice does not blink away at every foreground. Only the person's own request shows
        /// progress over it.
        if previousError == nil || trigger == .userRequest {
            status = .syncing
        }
        guard let result = await perform(admission, generation: generation) else {
            Self.logger.info("Discarding a sync run the status moved on from")
            return
        }
        finish(result, previousError: previousError, from: generation)
    }

    /// The trigger that may do the most among those that arrived during the last run.
    private func takePendingTrigger() -> SyncTrigger? {
        if activationAwaitsRun {
            activationAwaitsRun = false
            // The download began before the activation and may have missed what it asks for, so it runs once the
            // interval ends rather than now.
            if activationCooldown != nil {
                activationHeld = true
            } else if !pendingTriggers.contains(.activation) {
                pendingTriggers.append(.activation)
            }
        }
        guard !pendingTriggers.isEmpty else { return nil }
        let error = status.error
        /// The network coming back mid-run matters only if the run ended unable to reach iCloud.
        let triggers = pendingTriggers.filter { $0 != .networkRestored || error == .offline }
        pendingTriggers = []
        let attempt = nextAttempt
        let throttle = throttledUntil
        let reach: (SyncTrigger) -> Int = { trigger in
            let scope: Int
            switch SyncAdmission.decide(for: trigger, after: error, nextAttempt: attempt, throttledUntil: throttle) {
            case .full: scope = 2
            case .downloadOnly: scope = 1
            case .none: return 0
            }
            /// Between equals, the person's request wins, since only it shows progress.
            return scope * 2 + (trigger == .userRequest ? 1 : 0)
        }
        guard let next = triggers.max(by: { reach($0) < reach($1) }), reach(next) > 0 else { return nil }
        return next
    }

    /// Nil when the status moved on while the run was in flight.
    private func perform(_ requested: SyncAdmission, generation: Int) async -> RunResult? {
        downloadIsAheadInRun = true
        defer { downloadIsAheadInRun = false }
        let transport = currentTransport()
        var admission = requested
        switch await confirmAccount(using: transport, generation: generation) {
        case .superseded:
            return nil
        case .failed(let failure):
            return RunResult(admission: admission, failure: failure)
        case .ready(let isNewAccount):
            /// A condition the last account was under says nothing about this one.
            if isNewAccount {
                admission = .full
            }
        }
        await pushChannel.saveSubscriptionIfNeeded { try await transport.saveSubscription() }

        guard let result = await pullThenPush(admission, generation: generation, using: transport) else { return nil }
        let zone = metadata.zoneState
        let nextZone = zone.after(failure: result.failure, reachedZone: false)
        /// The old zone's records went with it. Kept, their system fields would make every later
        /// save into a zone another device recreated fail as an unknown record.
        if nextZone == .removed, zone != .removed {
            dropRecordCache()
            metadata.saveToken(nil)
            pushChannel.forgetSubscription()
        }
        metadata.zoneState = nextZone
        return result
    }

    /// Reads the account before any request, so a signed-out or restricted account is reported as
    /// itself rather than as whatever the first request fails with. Adopting its id is what keeps
    /// another account's token, tombstones and cached records from being used against this one.
    private func confirmAccount(using transport: any IOSSyncTransport, generation: Int) async -> AccountCheck {
        do {
            let accountStatus = try await transport.accountStatus()
            if let blocker = SyncBlocker(accountStatus: accountStatus) {
                return .failed(SyncStepFailure(failure: .blocked(blocker), error: .blocked(blocker), retryAfter: nil))
            }
            let accountId = try await transport.currentAccountId()
            guard generation == statusGeneration else { return .superseded }
            return .ready(isNewAccount: adoptAccount(accountId))
        } catch {
            Self.logger.error("Could not read the iCloud account: \(error.localizedDescription, privacy: .private)")
            return .failed(await refined(SyncStepFailure(error), using: transport))
        }
    }

    /// Whether the account differs from the one this device last synced with.
    private func adoptAccount(_ accountId: String) -> Bool {
        switch metadata.adoptAccount(accountId) {
        case .firstSeen, .unchanged:
            return false
        case .switched:
            Self.logger.notice("The iCloud account changed, so sync starts over and pending edits go to the new account")
        case .previousAccountUnknown:
            Self.logger.notice("An earlier build synced without recording its iCloud account, so sync starts over once")
        }
        dropRecordCache()
        lastSyncDate = metadata.lastSyncDate
        return true
    }

    private func pullThenPush(
        _ admission: SyncAdmission,
        generation: Int,
        using transport: any IOSSyncTransport
    ) async -> RunResult? {
        /// Only a run that may upload creates the zone. A download looks for it, and finding it
        /// again is how this device learns another one brought deleted data back.
        if metadata.zoneState.createsZone(in: admission) {
            do {
                try await transport.ensureZoneExists()
                metadata.zoneState = .confirmed
            } catch {
                Self.logger.error("Could not create the sync zone: \(error.localizedDescription, privacy: .private)")
                return RunResult(admission: admission, failure: await refined(SyncStepFailure(error), using: transport))
            }
        }

        uploadMembershipOnceWritable()
        var pulled: PullResult
        downloadIsAheadInRun = false
        do {
            pulled = try await fetchChanges(using: transport)
        } catch {
            Self.logger.error("Pull failed: \(error.localizedDescription, privacy: .private)")
            guard generation == statusGeneration else { return nil }
            guard let failure = metadata.zoneState.reconciled(downloadFailure: SyncStepFailure(error)) else {
                return RunResult(admission: admission, failure: nil)
            }
            return RunResult(admission: admission, failure: await refined(failure, using: transport))
        }
        guard generation == statusGeneration else { return nil }
        metadata.zoneState = .confirmed

        let recovered: Set<String>
        (pulled, recovered) = await recoveringHeldChanges(into: pulled, using: transport)
        guard generation == statusGeneration else { return nil }
        // A record the zone listed but this pull could not read is still there, saved after any held deletion.
        let live = Set((pulled.changedRecords.map(\.recordID) + pulled.unreadRecordIDs).map(\.recordName))
        let (changes, settledDeletions) = settlingUnreadableCopies(pullChanges(pulled), live: live)
        let keptEdits = pendingEditRecordNames()
        let connCount = changes.changedConnections.count
        let groupCount = changes.changedGroups.count
        let tagCount = changes.changedTags.count
        let queryCount = changes.savedQueries.changedQueries.count
        let folderCount = changes.savedQueries.changedFolders.count
        Self.logger.info(
            "Pulled \(connCount) connections, \(groupCount) groups, \(tagCount) tags, \(queryCount) saved queries, \(folderCount) folders"
        )

        let applied = applyRemoteChanges(changes)
        guard applied != .notSaved else {
            return RunResult(admission: admission, failure: .pullNotSaved)
        }
        startActivationCooldown()
        // Committed before the upload, so a failed upload does not make every later run download everything again.
        if applied == .saved {
            metadata.deletionsHeldForUnreadableCopies.subtract(settledDeletions)
            metadata.changesHeldForUnreadableCopies.subtract(recovered)
            if let newToken = pulled.newToken { metadata.saveToken(newToken) }
        }
        cacheRecords(pulled.changedRecords, takenBy: applied, keptEdits: keptEdits)
        recordCache.remove(pulled.deletedRecordIDs)
        settleLegacySSLModes(pulled: pulled.changedRecords)
        let heldDownload: SyncStepFailure? = applied == .saved ? nil : .pullNotSaved
        guard admission == .full else { return RunResult(admission: admission, failure: heldDownload) }
        // Turned off during the download, by the person or by the organization's managed configuration (core ADR
        // 0055), which takes effect with no setEnabled call: nothing more leaves the device.
        guard isEnabled() else {
            decide(.disabled(.userDisabled))
            return nil
        }
        let pushed = await push(using: transport)
        let download = heldDownload ?? (pushed.adoptedMergedSaves ? nil : .pullNotSaved)
        guard let pushFailure = pushed.failure else {
            return RunResult(admission: admission, failure: download)
        }
        let upload = await refined(pushFailure, using: transport)
        return RunResult(admission: admission, failure: SyncStepFailure.decisive(upload: upload, download: download))
    }

    private func fetchChanges(using transport: any IOSSyncTransport) async throws -> PullResult {
        // A delta never resends what an earlier build skipped, so a build that reads more types fetches everything once.
        if metadata.adoptReadableRecordTypes(Self.readableRecordTypes(projectSyncWritable: isProjectSyncWritable())) {
            Self.logger.notice("This build reads record types an earlier one skipped, so it fetches everything once")
            metadata.saveToken(nil)
        }
        do {
            return try await transport.pull(since: metadata.loadToken())
        } catch let error where SyncFailure(error) == .tokenExpired {
            Self.logger.warning("Change token expired, clearing it and fetching everything")
            metadata.saveToken(nil)
            return try await transport.pull(since: nil)
        }
    }

    /// CloudKit fails an operation with `notAuthenticated` for every account state that is not
    /// available, so a fresh status read says which one it is.
    private func refined(_ failure: SyncStepFailure, using transport: any IOSSyncTransport) async -> SyncStepFailure {
        guard case .blocked(let blocker) = failure.failure, blocker.isAccountState else { return failure }
        let current = try? await transport.accountStatus()
        let actual = current.flatMap { SyncBlocker(accountStatus: $0) } ?? .accountNotReady
        return SyncStepFailure(failure: .blocked(actual), error: .blocked(actual), retryAfter: failure.retryAfter)
    }

    /// Publishes the outcome of a run, unless something decided the status while it was in flight.
    private func finish(_ result: RunResult, previousError: SyncError?, from generation: Int) {
        guard generation == statusGeneration else {
            Self.logger.info("Discarding a sync outcome the status moved on from")
            return
        }
        let settlement = SyncSettlement(failure: result.failure, admission: result.admission, previousError: previousError)
        if settlement.stampsLastSync {
            metadata.lastSyncDate = Date()
            lastSyncDate = metadata.lastSyncDate
        }
        if settlement.resetsRetry {
            resetRetryState()
        }
        if settlement.needsUpload, !pendingTriggers.contains(.scheduledRetry) {
            pendingTriggers.append(.scheduledRetry)
        }
        if let counted = settlement.countedFailure {
            consecutiveFailures += 1
            let delay = SyncRetryPolicy.nextAttemptDelay(
                after: counted,
                consecutiveFailures: consecutiveFailures,
                retryAfter: result.failure?.retryAfter
            )
            nextAttempt = delay.map { Date().addingTimeInterval($0) }
            scheduleRetry(after: delay)
        }
        if settlement.throttles {
            let wait = SyncRetryPolicy.nextAttemptDelay(
                after: .busy,
                consecutiveFailures: 1,
                retryAfter: result.failure?.retryAfter
            ) ?? 30
            let until = Date().addingTimeInterval(wait)
            throttledUntil = until
            /// The next attempt comes once the throttle is over, never inside it, and also when
            /// nothing else was going to try again.
            if nextAttempt.map({ $0 < until }) ?? true {
                nextAttempt = until
                scheduleRetry(after: wait)
            }
        } else {
            throttledUntil = nil
        }
        status = settlement.status
    }

    private func scheduleRetry(after delay: TimeInterval?) {
        retryTask?.cancel()
        retryTask = nil
        guard let delay else { return }
        Self.logger.info("Next sync attempt in \(Int(delay), privacy: .public) s")
        retryTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(delay), tolerance: .seconds(delay / 10))
            guard !Task.isCancelled else { return }
            await self?.sync(.scheduledRetry)
        }
    }

    private func resetRetryState() {
        consecutiveFailures = 0
        nextAttempt = nil
        throttledUntil = nil
        retryTask?.cancel()
        retryTask = nil
    }

    /// The path can come back while a run is still retrying, before that run reports it could not
    /// reach iCloud, and the monitor reports the return only once. So a return during a run is kept
    /// for when it ends.
    private func networkDidReturn() {
        if runningSync != nil {
            if !pendingTriggers.contains(.networkRestored) {
                pendingTriggers.append(.networkRestored)
            }
        } else if status.error == .offline {
            Task { await sync(.networkRestored) }
        }
    }

    /// Settles the status from outside a run, which retires whatever run is in flight.
    private func decide(_ outcome: SyncStatus) {
        statusGeneration += 1
        status = outcome
    }

    // MARK: - Dirty / Tombstone Tracking

    func markDirty(_ connectionId: UUID) {
        markDirty([connectionId.uuidString], type: .connection)
    }

    func markDeleted(_ connectionId: UUID) {
        addTombstone(connectionId.uuidString, type: .connection)
    }

    func markDirtyGroup(_ groupId: UUID) {
        markDirty([groupId.uuidString], type: .group)
    }

    func markDeletedGroup(_ groupId: UUID) {
        addTombstone(groupId.uuidString, type: .group)
    }

    func markDirtyTag(_ tagId: UUID) {
        markDirty([tagId.uuidString], type: .tag)
    }

    func markDeletedTag(_ tagId: UUID) {
        addTombstone(tagId.uuidString, type: .tag)
    }

    func markDirtyProject(_ projectId: UUID) {
        markDirty([projectId.uuidString], type: .project)
    }

    func markDeletedProject(_ projectId: UUID) {
        addTombstone(projectId.uuidString, type: .project)
    }

    func markDirty(savedQueries queryIds: [UUID], folders folderIds: [UUID] = []) {
        markDirty(queryIds.map(\.uuidString), type: .favorite)
        markDirty(folderIds.map(\.uuidString), type: .favoriteFolder)
    }

    func markDeleted(savedQueries queryIds: [UUID], folders folderIds: [UUID] = []) {
        metadata.addTombstones(queryIds.map(\.uuidString), type: .favorite)
        metadata.addTombstones(folderIds.map(\.uuidString), type: .favoriteFolder)
    }

    private func markDirty(_ ids: [String], type: SyncRecordType) {
        for id in ids {
            editGenerations[EditKey(type: type, id: id), default: 0] += 1
        }
        metadata.markDirty(ids, type: type)
    }

    private func addTombstone(_ id: String, type: SyncRecordType) {
        metadata.addTombstone(id, type: type)
    }

    private func markAllLocalDataDirty() {
        guard let state = getCurrentState?() else { return }
        markDirty(state.connections.filter(\.participatesInSync).map(\.id.uuidString), type: .connection)
        markDirty(state.groups.map(\.id.uuidString), type: .group)
        markDirty(state.tags.map(\.id.uuidString), type: .tag)
        markDirty((getProjects?() ?? []).map(\.id.uuidString), type: .project)
        guard let savedQueries = getSavedQueries?() else { return }
        let syncs = uploads(in: state.connections)
        markDirty(savedQueries.queries.filter { syncs($0.connectionId) }.map(\.id.uuidString), type: .favorite)
        markDirty(savedQueries.folders.filter { syncs($0.connectionId) }.map(\.id.uuidString), type: .favoriteFolder)
    }

    // A record owned by a connection that never leaves the device (the sample) stays local too.
    private static func ownersKeptOff(in connections: [DatabaseConnection]) -> Set<UUID> {
        Set(connections.filter { !$0.participatesInSync }.map(\.id))
    }

    private static func ownerSyncs(keptOff: Set<UUID>) -> (UUID?) -> Bool {
        { owner in owner.map { !keptOff.contains($0) } ?? true }
    }

    private func uploads(in connections: [DatabaseConnection]) -> (UUID?) -> Bool {
        Self.ownerSyncs(keptOff: Self.ownersKeptOff(in: connections).union(unreadableOwnersKeptOff()))
    }

    /// An edit made while a run is in flight queues one more run instead of cancelling it, because
    /// a cancelled request reported a failure.
    func scheduleSyncAfterChange() {
        debounceTask?.cancel()
        guard isEnabled() else {
            debounceTask = nil
            return
        }
        debounceTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(2))
            guard !Task.isCancelled else { return }
            await self?.sync(.localChange)
        }
    }

    // MARK: - Apply

    // A copy an older iOS build stored lost the Mac's Preferred, which only the server's record still holds: the one this
    // pull brought, else the cached one, and nothing fresher exists once the cache is about to go.
    private func settleLegacySSLModes(pulled: [CKRecord] = []) {
        let latest = Dictionary(pulled.map { ($0.recordID.recordName, $0) }, uniquingKeysWith: { _, last in last })
        guard var connections = getCurrentState?()?.connections else { return }
        var changed = false
        for index in connections.indices {
            guard let local = connections[index].sslConfiguration, local.isLegacyRequire else { continue }
            let recordName = SyncRecordType.connection.recordName(for: connections[index].id.uuidString)
            // Only Preferred or Required is in question, so certificate paths edited on either side do not matter.
            guard let cached = latest[recordName] ?? recordCache.record(named: recordName),
                  let server = SyncRecordMapper.serverSSL(in: cached),
                  server.mode == local.mode else { continue }
            connections[index].sslConfiguration?.settleLegacyRequire(asMacPreferred: server.isMacPreferred)
            changed = true
        }
        if changed, onConnectionsChanged?(connections) != true {
            Self.logger.error("The SSL modes settled from the cached records were not saved")
        }
    }

    private func dropRecordCache() {
        settleLegacySSLModes()
        recordCache.removeAll()
    }

    private func applyRemoteChanges(_ remote: PullChanges) -> RemoteApply {
        guard let state = getCurrentState?() else { return .notSaved }
        // A project deleted on another device leaves its groups and connections in no project, as a delete here does.
        let merged = mergeConnections(local: state.connections, remote: remote)
        // A group deleted on another device hands its project to what it held here, as a delete here does. Once
        // records carry a project, a record this pull brought keeps the one it was sent with.
        let readsProjects = isProjectSyncWritable()
        let kept = ConnectionLibraryEditing.keepingProjects(
            ofGroupsRemovedFrom: state.groups,
            connectionsBefore: state.connections,
            groups: mergeGroups(local: state.groups, remote: remote),
            connections: merged.connections,
            connectionsWithOwnProject: readsProjects ? Set(remote.changedConnections.map(\.id)) : [],
            groupsWithOwnProject: readsProjects ? Set(remote.changedGroups.map(\.id)) : []
        )
        let cleared = ConnectionLibraryEditing.clearingProjects(
            remote.deletedProjectIDs,
            groups: kept.groups,
            connections: kept.connections
        )
        let connectionsSaved = onConnectionsChanged?(cleared.connections) ?? true
        // Marked read only once saved, so a pull whose save failed reads the cache again next time.
        if connectionsSaved { sshFieldsReadFromCache.formUnion(merged.adoptedFromCache) }
        let groupsSaved = onGroupsChanged?(cleared.groups) ?? true
        let tagsSaved = onTagsChanged?(mergeTags(local: state.tags, remote: remote)) ?? true
        guard connectionsSaved, groupsSaved, tagsSaved else {
            Self.logger.error("A pulled library change was not saved, so the change token is held")
            return .notSaved
        }
        var held: Set<SyncRecordType> = []
        if !applyRemoteProjects(remote) { held.insert(.project) }
        if !applyRemoteSavedQueries(remote.savedQueries) { held.formUnion([.favorite, .favoriteFolder]) }
        return held.isEmpty ? .saved : .held(held)
    }

    private func applyRemoteProjects(_ remote: PullChanges) -> Bool {
        guard !remote.changedProjects.isEmpty || !remote.deletedProjectIDs.isEmpty else { return true }
        guard let local = getProjects?() else {
            Self.logger.error("Projects arrived while the stored ones are not loaded, so the change token is held")
            return false
        }
        let merged = merge(
            local: local,
            changed: remote.changedProjects,
            deleted: remote.deletedProjectIDs,
            dirtyIds: metadata.dirtyIds(for: .project),
            tombstonedIds: tombstonedIds(for: .project)
        )
        guard onProjectsChanged?(merged) ?? true else {
            Self.logger.error("Pulled projects were not saved, so the change token is held")
            return false
        }
        return true
    }

    private func isProjectSyncWritable() -> Bool {
        schema.writesProjects
    }

    private func pullChanges(_ pulled: PullResult) -> PullChanges {
        PullChanges(pulled, over: getCurrentState?(), projectSyncWritable: isProjectSyncWritable())
    }

    // Membership made while the fields were not in Production never went up: a push carried the record without it
    // and cleared the mark. So the first run that can write it sends every project and member once, before a pull
    // that would otherwise read the server's empty field over them.
    private func uploadMembershipOnceWritable() {
        guard isProjectSyncWritable(), !defaults.bool(forKey: Self.membershipUploadedKey) else { return }
        guard let state = getCurrentState?(), let projects = getProjects?() else { return }
        guard adoptCachedMembership(in: state) else { return }
        markDirty(projects.map(\.id.uuidString), type: .project)
        markDirty(
            state.connections.filter { $0.participatesInSync && $0.projectId != nil }.map(\.id.uuidString),
            type: .connection
        )
        markDirty(state.groups.filter { $0.projectId != nil }.map(\.id.uuidString), type: .group)
        defaults.set(true, forKey: Self.membershipUploadedKey)
    }

    // A copy in no project whose cached record names one another device wrote takes it, once, before the first
    // push that writes the field. Otherwise an unrelated edit waiting to go up reads as removing that project.
    // After this run, no project here against a project in the cache is a removal made on this device.
    private func adoptCachedMembership(in state: LibraryState) -> Bool {
        var connections = state.connections
        var adoptedConnections = 0
        for index in connections.indices
            where connections[index].participatesInSync && connections[index].projectId == nil && connections[index].groupId == nil {
            guard let cached = recordCache.projectId(ofConnection: connections[index].id) else { continue }
            connections[index].projectId = cached
            adoptedConnections += 1
        }
        var groups = state.groups
        var adoptedGroups = 0
        for index in groups.indices where groups[index].projectId == nil && groups[index].parentId == nil {
            guard let cached = recordCache.projectId(ofGroup: groups[index].id) else { continue }
            groups[index].projectId = cached
            adoptedGroups += 1
        }
        guard adoptedConnections == 0 || onConnectionsChanged?(connections) == true,
              adoptedGroups == 0 || onGroupsChanged?(groups) == true
        else {
            Self.logger.error("The projects other devices assigned were not saved, so membership waits for the next run")
            return false
        }
        if adoptedConnections + adoptedGroups > 0 {
            Self.logger.info("Took the project of \(adoptedConnections + adoptedGroups, privacy: .public) records from their cached copies")
        }
        return true
    }

    // Read after the connection callbacks ran, so a connection deleted elsewhere has already taken its records.
    private func applyRemoteSavedQueries(_ remote: SavedQueryRemoteChanges) -> Bool {
        guard !remote.isEmpty else { return true }
        guard let local = getSavedQueries?() else {
            Self.logger.error("Saved queries arrived while the stored ones are not loaded, so the change token is held")
            return false
        }
        let keptOff = Self.ownersKeptOff(in: getCurrentState?()?.connections ?? []).union(unreadableOwnersKeptOff())
        let outcome = SavedQueryRemoteMerge.merge(
            local: local,
            remote: remote,
            pending: pendingSavedQueryEdits(),
            keptLocalOwners: keptOff
        )
        if outcome.contents != local {
            guard onSavedQueriesChanged?(outcome.contents) == true else {
                Self.logger.error("Pulled saved queries were not saved, so the change token is held")
                return false
            }
        }
        // Pushed even when nothing changed here: a stale copy that lost its keyword still holds it in iCloud.
        guard !outcome.releasedKeywordIds.isEmpty else { return true }
        Self.logger.info("Keyword conflicts resolved: \(outcome.releasedKeywordIds.count, privacy: .public)")
        let syncs = Self.ownerSyncs(keptOff: keptOff)
        let released = Set(outcome.releasedKeywordIds)
        let pushed = outcome.contents.queries.filter { released.contains($0.id) && syncs($0.connectionId) }
        markDirty(pushed.map(\.id.uuidString), type: .favorite)
        return true
    }

    private func pendingSavedQueryEdits() -> SavedQueryPendingEdits {
        SavedQueryPendingEdits(
            dirtyQueryIds: metadata.dirtyIds(for: .favorite),
            dirtyFolderIds: metadata.dirtyIds(for: .favoriteFolder),
            deletedQueryIds: tombstonedIds(for: .favorite),
            deletedFolderIds: tombstonedIds(for: .favoriteFolder)
        )
    }

    private func tombstonedIds(for type: SyncRecordType) -> Set<String> {
        Set(metadata.tombstones(for: type).map(\.id))
    }

    // MARK: - Push

    private struct PushResult {
        var failure: SyncStepFailure?
        // False when a merged save could not be written here, which holds the run like a pull that was not saved.
        var adoptedMergedSaves = true
    }

    /// Whatever went through is settled even when a later batch threw, so a saved record is not
    /// sent again and a cached record does not stand in with a stale change tag.
    private func push(using transport: any IOSSyncTransport) async -> PushResult {
        let zoneID = await transport.currentZoneID
        guard let state = getCurrentState?() else { return PushResult() }
        let generationsAtPush = editGenerations
        let batch = pushBatch(from: state, savedQueries: getSavedQueries?(), in: zoneID)
        guard !batch.edits.isEmpty || !batch.deletions.isEmpty else { return PushResult() }

        let edits = Dictionary(batch.edits.map { ($0.recordID, $0) }, uniquingKeysWith: { _, last in last })
        var outcome: PushOutcome
        var interruption: (any Error)?
        do {
            outcome = try await SyncConflictRebase.push(
                records: batch.edits.map(\.record),
                deletions: batch.deletions,
                edits: edits
            ) {
                guard self.isEnabled() else { throw CancellationError() }
                return try await transport.push(records: $0, deletions: $1)
            } fetch: {
                guard self.isEnabled() else { throw CancellationError() }
                return try await transport.fetch(recordIDs: $0)
            }
        } catch let interrupted as SyncPushInterruption {
            outcome = interrupted.completed
            interruption = interrupted.cause
        } catch {
            Self.logger.error("Push failed: \(error.localizedDescription, privacy: .private)")
            return PushResult(failure: SyncStepFailure(error))
        }
        outcome.acceptMissingDeletions(of: batch.deletions)
        let adopted = settle(outcome, edits: edits, generationsAtPush: generationsAtPush)

        let itemFailure = SyncStepFailure(outcome)
        if let interruption {
            Self.logger.error("Push stopped part way: \(interruption.localizedDescription, privacy: .private)")
            /// A blocker an earlier batch hit explains the interruption too; anything less does not.
            let failure = itemFailure.flatMap { $0.failure.stopsUpload ? $0 : nil } ?? SyncStepFailure(interruption)
            return PushResult(failure: failure, adoptedMergedSaves: adopted)
        }
        if let itemFailure {
            let pending = outcome.failures.count
            Self.logger.error("Push left \(pending, privacy: .public) items pending: \(String(describing: itemFailure.failure), privacy: .public)")
        }
        return PushResult(failure: itemFailure, adoptedMergedSaves: adopted)
    }

    private func settle(_ outcome: PushOutcome, edits: [CKRecord.ID: SyncRecordEdit], generationsAtPush: [EditKey: Int]) -> Bool {
        recordCache.store(outcome.savedBases(pushed: edits))
        recordCache.remove(Array(outcome.deletedRecordIDs))

        for recordID in outcome.savedRecords.keys {
            guard let parsed = SyncRecordMapper.parse(recordName: recordID.recordName) else { continue }
            let key = EditKey(type: parsed.type, id: parsed.id)
            guard editGenerations[key] == generationsAtPush[key] else { continue }
            editGenerations[key] = nil
            metadata.removeDirty(parsed.id, type: parsed.type)
        }

        for recordID in outcome.deletedRecordIDs {
            guard let parsed = SyncRecordMapper.parse(recordName: recordID.recordName) else { continue }
            metadata.removeTombstone(parsed.id, type: parsed.type)
        }

        return adoptRebasedSaves(outcome)
    }

    // A rebased save holds another device's change too, which the local copy takes as from a pull.
    private func adoptRebasedSaves(_ outcome: PushOutcome) -> Bool {
        let rebased = outcome.savedRecords.filter { outcome.rebasedRecordIDs.contains($0.key) }.map(\.value)
        guard !rebased.isEmpty else { return true }
        let keptEdits = pendingEditRecordNames()
        let pulled = PullResult(changedRecords: rebased, deletedRecordIDs: [], newToken: nil)
        let applied = applyRemoteChanges(pullChanges(pulled))
        guard applied != .notSaved else {
            Self.logger.error("A merged save was not applied here, so the next pull brings it")
            return false
        }
        cacheRecords(rebased, takenBy: applied, keptEdits: keptEdits)
        return applied == .saved
    }

    // The cache holds only what the local copy holds: a copy that kept its edit keeps the record the edit
    // was made on, so its push is refused and merged instead of restating fields it never changed.
    private func cacheRecords(_ records: [CKRecord], takenBy applied: RemoteApply, keptEdits: Set<String>) {
        var heldTypes: Set<String> = []
        if case .held(let types) = applied { heldTypes = Set(types.map(\.rawValue)) }
        // A record whose copy here this device cannot read was not taken, so it stays out until a build that reads it.
        let unreadable = unreadableCopies().recordNames
        // A project the pull skipped while project sync is off stays out until the full fetch that applies it.
        let readsProjects = isProjectSyncWritable()
        recordCache.store(records.filter { record in
            !keptEdits.contains(record.recordID.recordName)
                && !unreadable.contains(record.recordID.recordName)
                && !heldTypes.contains(record.recordType)
                && (readsProjects || record.recordType != SyncRecordType.project.rawValue)
        })
    }

    // With no cached record there is no base to keep, and the pulled one serves as well as any.
    private func pendingEditRecordNames() -> Set<String> {
        var names: Set<String> = []
        for type in [SyncRecordType.connection, .group, .tag, .favorite, .favoriteFolder, .project] {
            for id in metadata.dirtyIds(for: type).union(tombstonedIds(for: type)) {
                let name = type.recordName(for: id)
                if recordCache.holdsRecord(named: name) {
                    names.insert(name)
                }
            }
        }
        return names
    }

    private func pushBatch(
        from state: LibraryState,
        savedQueries: SavedQueryContents?,
        in zoneID: CKRecordZone.ID
    ) -> (edits: [SyncRecordEdit], deletions: [CKRecord.ID]) {
        var edits: [SyncRecordEdit] = []
        var deletions: [CKRecord.ID] = []

        let dirtyConnIDs = metadata.dirtyIds(for: .connection)
        for connection in state.connections
            where connection.participatesInSync && dirtyConnIDs.contains(connection.id.uuidString) {
            let base = cachedRecord(.connection, id: connection.id.uuidString, in: zoneID)
            edits.append(SyncRecordMapper.edit(connection, base: base, zoneID: zoneID, schema: schema))
        }

        let dirtyGroupIDs = metadata.dirtyIds(for: .group)
        for group in state.groups where dirtyGroupIDs.contains(group.id.uuidString) {
            let base = cachedRecord(.group, id: group.id.uuidString, in: zoneID)
            edits.append(SyncRecordMapper.edit(group, base: base, zoneID: zoneID, schema: schema))
        }

        let dirtyTagIDs = metadata.dirtyIds(for: .tag)
        for tag in state.tags where dirtyTagIDs.contains(tag.id.uuidString) {
            let base = cachedRecord(.tag, id: tag.id.uuidString, in: zoneID)
            edits.append(SyncRecordMapper.edit(tag, base: base, zoneID: zoneID))
        }

        let dirtyProjectIDs = metadata.dirtyIds(for: .project)
        for project in getProjects?() ?? [] where dirtyProjectIDs.contains(project.id.uuidString) {
            let base = cachedRecord(.project, id: project.id.uuidString, in: zoneID)
            edits.append(SyncRecordMapper.edit(project, base: base, zoneID: zoneID, schema: schema))
        }

        var deletedTypes: [SyncRecordType] = [.connection, .group, .tag, .project]
        if let savedQueries {
            edits += savedQueryEdits(savedQueries, connections: state.connections, in: zoneID)
            deletedTypes += [.favorite, .favoriteFolder]
        }

        for type in deletedTypes {
            for tombstone in metadata.tombstones(for: type) {
                deletions.append(SyncRecordMapper.recordID(type: type, id: tombstone.id, in: zoneID))
            }
        }

        return (edits, deletions)
    }

    private func cachedRecord(_ type: SyncRecordType, id: String, in zoneID: CKRecordZone.ID) -> CKRecord? {
        recordCache.record(for: SyncRecordMapper.recordID(type: type, id: id, in: zoneID))
    }

    private func savedQueryEdits(
        _ contents: SavedQueryContents,
        connections: [DatabaseConnection],
        in zoneID: CKRecordZone.ID
    ) -> [SyncRecordEdit] {
        let syncs = uploads(in: connections)
        let dirtyFolderIds = metadata.dirtyIds(for: .favoriteFolder)
        let dirtyQueryIds = metadata.dirtyIds(for: .favorite)
        let folders = contents.folders
            .filter { dirtyFolderIds.contains($0.id.uuidString) && syncs($0.connectionId) }
            .map { SyncRecordMapper.edit($0, base: cachedRecord(.favoriteFolder, id: $0.id.uuidString, in: zoneID), zoneID: zoneID) }
        let queries = contents.queries
            .filter { dirtyQueryIds.contains($0.id.uuidString) && syncs($0.connectionId) }
            .map { SyncRecordMapper.edit($0, base: cachedRecord(.favorite, id: $0.id.uuidString, in: zoneID), zoneID: zoneID) }
        return folders + queries
    }

    // MARK: - Merge

    private func mergeConnections(
        local: [DatabaseConnection],
        remote: PullChanges
    ) -> (connections: [DatabaseConnection], adoptedFromCache: Set<UUID>) {
        let pulledRoutes = Dictionary(
            remote.changedConnections.map { ($0.id, $0.sshRoute) },
            uniquingKeysWith: { _, last in last }
        )
        var adopted: Set<UUID> = []
        let connections = merge(
            local: local,
            changed: remote.changedConnections,
            deleted: remote.deletedConnectionIDs,
            dirtyIds: metadata.dirtyIds(for: .connection),
            tombstonedIds: tombstonedIds(for: .connection)
        ).map { connection -> DatabaseConnection in
            // Only a Mac writes the route, so a copy with edits waiting to go up still takes the pulled one.
            if let pulledRoute = pulledRoutes[connection.id] {
                var routed = connection
                routed.sshRoute = pulledRoute
                return routed
            }
            guard let cached = adoptingCachedSSHFields(connection) else { return connection }
            adopted.insert(connection.id)
            return cached
        }
        return (connections, adopted)
    }

    // A connection stored before this build read `sshProfileId` lacks it until its record changes
    // again, and the record pulled earlier already holds it. A record in this
    // pull is newer than the cache, which is written only after it.
    private func adoptingCachedSSHFields(_ connection: DatabaseConnection) -> DatabaseConnection? {
        guard connection.sshConfiguration != nil, connection.sshProfileId == nil,
              !connection.clearsSSHProfileLink,
              !sshFieldsReadFromCache.contains(connection.id)
        else { return nil }
        // The cache is keyed by record name alone, so any zone finds it.
        let recordID = SyncRecordMapper.recordID(type: .connection, id: connection.id.uuidString, in: CKRecordZone.default().zoneID)
        guard let record = recordCache.record(for: recordID),
              let cached = SyncRecordMapper.toConnection(record)
        else { return nil }
        // The profile's password goes to the server this copy names, so a copy that names another one takes no link.
        guard cached.sshConfiguration?.publishedRouteInput == connection.sshConfiguration?.publishedRouteInput else { return nil }
        var adopted = connection
        adopted.sshProfileId = cached.sshProfileId
        return adopted
    }

    private func mergeGroups(local: [ConnectionGroup], remote: PullChanges) -> [ConnectionGroup] {
        merge(
            local: local,
            changed: remote.changedGroups,
            deleted: remote.deletedGroupIDs,
            dirtyIds: metadata.dirtyIds(for: .group),
            tombstonedIds: tombstonedIds(for: .group)
        )
    }

    private func mergeTags(local: [ConnectionTag], remote: PullChanges) -> [ConnectionTag] {
        merge(
            local: local,
            changed: remote.changedTags,
            deleted: remote.deletedTagIDs,
            dirtyIds: metadata.dirtyIds(for: .tag),
            tombstonedIds: tombstonedIds(for: .tag)
        )
    }

    private func merge<Item: Identifiable & Equatable>(
        local: [Item],
        changed: [Item],
        deleted: Set<UUID>,
        dirtyIds: Set<String>,
        tombstonedIds: Set<String>
    ) -> [Item] where Item.ID == UUID {
        var result = local.filter { !deleted.contains($0.id) }
        // A record deleted here and not pushed yet stays deleted, or the pull brings it back before the push.
        for remoteItem in changed
            where !deleted.contains(remoteItem.id) && !tombstonedIds.contains(remoteItem.id.uuidString) {
            guard let index = result.firstIndex(where: { $0.id == remoteItem.id }) else {
                result.append(remoteItem)
                continue
            }
            // Taken even when `==`: a path in the other spelling of é is another file.
            guard !dirtyIds.contains(remoteItem.id.uuidString) else { continue }
            result[index] = remoteItem
        }
        return result
    }
}
