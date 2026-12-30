import Combine
import Foundation
import os
@testable import TablePro
import TableProFFI
import TableProSyncTransport
import TableProTestSupport
import Testing

// What the moves did, in order, across the services, CloudKit and the stored provider. Each service's calls carry the
// provider it was opened for.
private final class MoveLog: @unchecked Sendable {
    private let events = OSAllocatedUnfairLock(uncheckedState: [String]())

    func append(_ event: String) {
        events.withLockUnchecked { $0.append(event) }
    }

    var all: [String] {
        events.withLockUnchecked { $0 }
    }
}

private struct ScriptedFailure: Error {}

private final class FakeMoveEngine: SyncMoveEngine, @unchecked Sendable {
    struct State {
        var provider: SyncProviderTag?
        var keys: KeyStateInfo = .approved(av: 1, keyDevice: "DEVICE")
        // What a key pass reads, as one the server answers with the account's keys.
        var keysAfterPass: KeyStateInfo?
        var scopes: [ScopeStatusInfo] = []
        var moveFails = false
        // What choosing TablePro Sync throws, as the core's move does when its last iCloud pass fails.
        var moveError: CoreError?
        var moveGate: AsyncGate?
        var moveBackGate: AsyncGate?
        var keysGate: AsyncGate?
        var logsClose = false
        // What the core's `open_move` answers, or throws.
        var openMove: OpenMoveInfo?
        var openMoveError: CoreError?
        var openMoveGate: AsyncGate?
        var openMoveReads = 0
        // What the next reads of the plan for another account throw, one each, then what they answer.
        var newIdentityReadFailures = 0
        var newIdentityUnsent: UInt64 = 2
        var newIdentityChoiceError: CoreError?
    }

    let opened: SyncProviderTag
    private let log: MoveLog
    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    init(opened: SyncProviderTag, log: MoveLog) {
        self.opened = opened
        self.log = log
        state.withLockUnchecked { $0.provider = opened }
    }

    deinit {
        if read({ $0.logsClose }) {
            log.append("\(name) closed")
        }
    }

    private var name: String {
        switch opened {
        case .off: "off"
        case .icloud: "icloud"
        case .tableproSync: "tablepro-sync"
        }
    }

    func update(_ change: (inout State) -> Void) {
        state.withLockUnchecked { change(&$0) }
    }

    func read<Value>(_ value: (State) -> Value) -> Value {
        state.withLockUnchecked { value($0) }
    }

    func status() -> SyncStatusInfo {
        SyncStatusInfo(
            provider: read { $0.provider },
            phase: .idle,
            lastPassMs: nil,
            lastSyncedMs: nil,
            problem: nil,
            waitingApprovals: 0,
            conflicts: 0,
            held: 0,
            queuedChanges: 0,
            unsynced: .zero
        )
    }

    func scopeStatuses() -> [ScopeStatusInfo] {
        read { $0.scopes }
    }

    func syncNow(why: PassReasonTag) async throws {
        log.append("\(name) syncNow")
    }

    func syncKeysNow() async throws {
        log.append("\(name) syncKeysNow")
        update { state in
            if let after = state.keysAfterPass {
                state.keys = after
            }
        }
    }

    // TablePro Sync chosen is the core's move from iCloud, or its first upload from Off.
    func chooseProvider(provider: SyncProviderTag) async throws {
        log.append("\(name) chooseProvider \(provider)")
        if provider == .tableproSync {
            await read { $0.moveGate }?.wait()
            if read({ $0.moveFails }) {
                throw ScriptedFailure()
            }
            if let error = read({ $0.moveError }) {
                throw error
            }
        }
        update {
            $0.provider = provider
            // TablePro Sync's service kept over a move back ends it, as the core does.
            if opened == .tableproSync, provider == .tableproSync, $0.openMove?.target == .icloud {
                $0.openMove = nil
            }
        }
    }

    func setCategories(categories: SyncCategoriesArg) async throws {
        log.append("\(name) setCategories \(categories.offKinds.count) off, passwords \(categories.passwords)")
    }

    func keyState() async throws -> KeyStateInfo {
        log.append("\(name) keyState")
        await read { $0.keysGate }?.wait()
        return read { $0.keys }
    }

    func planMoveToService() async throws -> MovePlanInfo {
        MovePlanInfo(records: 12, localConnections: 2, turnedOff: 1, secretsToSeal: 3)
    }

    func moveToService() async throws {
        log.append("\(name) moveToService")
    }

    func moveToServiceWithoutIcloud() async throws {
        log.append("\(name) moveToServiceWithoutIcloud")
        update { $0.provider = .tableproSync }
    }

    func planMoveToIcloud() async throws -> MoveBackPlanInfo {
        log.append("\(name) planMoveToIcloud")
        return MoveBackPlanInfo(icloudDeletions: 3)
    }

    func moveToIcloud(confirmedDeletions: UInt64) async throws {
        log.append("\(name) moveToIcloud \(confirmedDeletions)")
        await read { $0.moveBackGate }?.wait()
        if read({ $0.moveFails }) {
            throw ScriptedFailure()
        }
    }

    func planNewIdentity() async throws -> NewIdentityPlanInfo {
        log.append("\(name) planNewIdentity")
        let fails = state.withLockUnchecked { state in
            guard state.newIdentityReadFailures > 0 else { return false }
            state.newIdentityReadFailures -= 1
            return true
        }
        if fails {
            throw ScriptedFailure()
        }
        return NewIdentityPlanInfo(unsent: read { $0.newIdentityUnsent }, account: "acct-new")
    }

    func chooseForNewIdentity(choice: NewIdentityChoiceTag, account: String) async throws {
        log.append("\(name) chooseForNewIdentity \(choice) \(account)")
        if let error = read({ $0.newIdentityChoiceError }) {
            throw error
        }
    }

    func deleteIcloudZone() async throws {
        log.append("\(name) deleteIcloudZone")
    }

    func openMove() async throws -> OpenMoveInfo? {
        await read { $0.openMoveGate }?.wait()
        defer { update { $0.openMoveReads += 1 } }
        if let error = read({ $0.openMoveError }) {
            throw error
        }
        return read { $0.openMove }
    }
}

@MainActor
private final class Fixture {
    let log = MoveLog()
    let slice: SettingsSlice<SyncSettings>
    let engineChanges = PassthroughSubject<Void, Never>()
    let keyChanges = PassthroughSubject<Void, Never>()
    // What the core's key state reads now, and how many reads asked for it.
    var keys: KeyStateInfo?
    var failsNextKeyRead = false
    private(set) var keyReads = 0
    // The one service open at a time, as `SyncEngineHost` keeps it: opening another replaces it.
    private(set) var opened: FakeMoveEngine?
    var iCloudRuns = false
    var iCloudStopReason: DisableReason?
    var cloudKitClosed = true
    var snapshot = ManagedPolicySnapshot()
    var passesGate: AsyncGate?
    var prepare: (FakeMoveEngine) -> Void = { _ in }
    var sessionID: String?
    private(set) var moves: ProviderMoves!

    init(provider: SyncProviderSetting, open: SyncProviderTag? = nil) {
        var settings = SyncSettings.default
        settings.provider = provider
        slice = SettingsSlice(settings)
        iCloudRuns = provider == .iCloud
        slice.attach { [unowned self] _, new in
            log.append("provider \(new.provider.rawValue)")
            iCloudRuns = new.provider == .iCloud
        }
        let host = ProviderMoveHost(
            engine: { [unowned self] provider in service(for: provider) },
            openedEngine: { [unowned self] provider in
                guard let opened, provider == .off || opened.opened == provider else { return nil }
                return opened
            },
            engineChanges: engineChanges.eraseToAnyPublisher(),
            keyChanges: keyChanges.eraseToAnyPublisher(),
            // As the live host, which reads the key state on the open service only.
            keyState: { [unowned self] in
                keyReads += 1
                if failsNextKeyRead {
                    failsNextKeyRead = false
                    throw ScriptedFailure()
                }
                return opened == nil ? nil : keys
            },
            iCloudRuns: { [unowned self] in iCloudRuns },
            iCloudStopReason: { [unowned self] in iCloudStopReason },
            passesFinished: { [unowned self] in
                log.append("passesFinished")
                await passesGate?.wait()
            },
            cloudKit: CloudKitReach(
                isClosed: { [unowned self] in cloudKitClosed },
                open: { [unowned self] in
                    log.append("openCloudKit")
                    cloudKitClosed = false
                },
                close: { [unowned self] in
                    log.append("closeCloudKit")
                    cloudKitClosed = true
                }
            ),
            policy: { [unowned self] in snapshot },
            session: { [unowned self] in sessionID },
            closeEngine: { [unowned self] in
                log.append("closeEngine")
                opened = nil
            }
        )
        moves = ProviderMoves(host: host, settings: slice)
        if let open {
            _ = service(for: open)
        }
    }

    func service(for provider: SyncProviderTag) -> FakeMoveEngine {
        if let opened, provider == .off || opened.opened == provider {
            return opened
        }
        let engine = FakeMoveEngine(opened: provider, log: log)
        prepare(engine)
        opened = engine
        return engine
    }

    var provider: SyncProviderSetting {
        slice.value.provider
    }
}

@MainActor
struct ProviderMovesTests {
    nonisolated private static func failure(_ code: String) -> CoreError {
        .Failed(info: ErrorInfo(
            code: code,
            codes: [code],
            message: code,
            server: nil,
            path: nil,
            secret: nil,
            hostKey: nil,
            tlsFailure: nil,
            ai: nil
        ))
    }

    // MARK: - Key state

    // E2E 0114 O2: a Mac left out of a key change read Up to Date, since the Sync pane never heard the keys.
    @Test("The key state follows the core's key signal, read once after the open and the last one winning")
    func keyStateFollowsTheKeySignal() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.keys = .approved(av: 1, keyDevice: "D")
        fixture.moves.start()
        try await waitUntil { fixture.moves.keyState == .approved(av: 1, keyDevice: "D") }
        let afterOpen = fixture.keyReads

        fixture.keys = .locked(cause: .leftOutOfRotation)
        fixture.keyChanges.send()
        try await waitUntil { fixture.moves.keyState == .locked(cause: .leftOutOfRotation) }
        fixture.engineChanges.send()
        let afterStatus = fixture.keyReads

        #expect(afterOpen == 1)
        #expect(afterStatus == 2)
        #expect(!fixture.log.all.contains { $0.contains("keyState") })
    }

    // Codex review: the core does not signal an unchanged key state again, so a failed read must not stick.
    @Test("A key read that failed is read again on the next status")
    func aFailedKeyReadIsReadAgain() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.keys = .approved(av: 1, keyDevice: "D")
        fixture.moves.start()
        try await waitUntil { fixture.moves.keyState == .approved(av: 1, keyDevice: "D") }

        fixture.keys = .locked(cause: .leftOutOfRotation)
        fixture.failsNextKeyRead = true
        fixture.keyChanges.send()
        try await waitUntil { fixture.keyReads >= 2 && !fixture.failsNextKeyRead }
        let afterFailure = fixture.moves.keyState
        fixture.engineChanges.send()

        try await waitUntil { fixture.moves.keyState == .locked(cause: .leftOutOfRotation) }
        #expect(afterFailure == .approved(av: 1, keyDevice: "D"))
    }

    // Codex review: a sign-in change installs the new service after its first pass signalled the keys.
    @Test("A service that opens after the key signal is read when it opens")
    func aServiceThatOpensLaterIsRead() async throws {
        let fixture = Fixture(provider: .off)
        fixture.moves.start()
        fixture.keys = .locked(cause: .leftOutOfRotation)
        fixture.keyChanges.send()
        try await waitUntil { fixture.keyReads >= 1 }
        let beforeOpen = fixture.moves.keyState

        _ = fixture.service(for: .off)
        fixture.engineChanges.send()

        try await waitUntil { fixture.moves.keyState == .locked(cause: .leftOutOfRotation) }
        #expect(beforeOpen == nil)
        #expect(fixture.keyReads == 2)
    }

    // MARK: - To TablePro Sync

    @Test("From iCloud the move runs on iCloud's service, then the provider changes and TablePro Sync's takes the first pass")
    func moveFromICloud() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)

        let outcome = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(outcome == .moved)
        #expect(fixture.log.all == [
            "icloud keyState", "icloud chooseProvider tableproSync", "provider tablepro-sync", "passesFinished",
            "tablepro-sync syncNow"
        ])
        #expect(fixture.provider == .tableproSync)
        #expect(fixture.opened?.opened == .tableproSync)
        #expect(!fixture.moves.awaitsMove)
    }

    @Test("A move confirmed under one sign-in chooses nothing once another holds the account, before or while it reads the keys")
    func moveConfirmedUnderAnotherSignInStops() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.sessionID = "session-b"

        await #expect(throws: ProviderMoveError.signInChanged) {
            try await fixture.moves.moveToService(confirmedUnder: "session-a")
        }
        #expect(fixture.log.all.isEmpty)

        let gate = AsyncGate()
        fixture.opened?.update { $0.keysGate = gate }
        fixture.sessionID = "session-a"
        let moving = Task { try await fixture.moves.moveToService(confirmedUnder: "session-a") }
        await gate.arrived(1)
        fixture.sessionID = "session-b"
        await gate.open()

        await #expect(throws: ProviderMoveError.signInChanged) { try await moving.value }
        #expect(fixture.log.all == ["icloud keyState"])
        #expect(fixture.provider == .iCloud)
    }

    @Test("A move back confirmed under one sign-in runs nothing once another holds the account")
    func moveBackConfirmedUnderAnotherSignInStops() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.sessionID = "session-b"

        await #expect(throws: ProviderMoveError.signInChanged) {
            try await fixture.moves.moveToICloud(confirmedDeletions: 3, confirmedUnder: "session-a")
        }

        #expect(fixture.log.all.isEmpty)
        #expect(fixture.provider == .tableproSync)
    }

    @Test("From Off it is the first upload, on the service open for Off")
    func moveFromOff() async throws {
        let fixture = Fixture(provider: .off)

        _ = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(fixture.log.all == [
            "off keyState", "off chooseProvider tableproSync", "provider tablepro-sync", "tablepro-sync syncNow"
        ])
        #expect(fixture.provider == .tableproSync)
    }

    @Test("The first pass runs once the service that made the first upload is let go, as TablePro Sync's waits for its file")
    func firstPassAfterTheMovedServiceGoes() async throws {
        let fixture = Fixture(provider: .off)
        fixture.prepare = { $0.update { $0.logsClose = true } }

        _ = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(fixture.log.all == [
            "off keyState", "off chooseProvider tableproSync", "provider tablepro-sync", "off closed",
            "tablepro-sync syncNow"
        ])
    }

    @Test("Without the account's keys nothing changes and nothing goes up")
    func needsKeysChangesNothing() async throws {
        let states: [KeyStateInfo] = [
            .noKeys, .needsApproval(request: nil), .locked(cause: .deviceRemoved), .noDeviceStore, .interactiveSignInRequired
        ]
        for keys in states {
            let fixture = Fixture(provider: .iCloud)
            fixture.prepare = { $0.update { $0.keys = keys } }

            let outcome = try await fixture.moves.moveToService(confirmedUnder: nil)

            #expect(outcome == .needsKeys(keys))
            #expect(fixture.log.all == ["icloud keyState"])
            #expect(fixture.provider == .iCloud)
        }
    }

    // A service a sign-in just opened again has read no key kinds, and Check Again would have waited on its pass.
    @Test("A key state not read yet takes one key pass before the move asks for anything")
    func unreadKeysTakeOneKeyPass() async throws {
        let fixture = Fixture(provider: .iCloud)
        fixture.prepare = { $0.update { $0.keys = .unknown; $0.keysAfterPass = .noKeys } }

        let outcome = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(outcome == .needsKeys(.noKeys))
        #expect(fixture.log.all == ["icloud keyState", "icloud syncKeysNow", "icloud keyState"])
        #expect(fixture.provider == .iCloud)
    }

    @Test("A move that fails keeps the stored provider, so Try Again runs on the same service")
    func failedMoveKeepsTheProvider() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.opened?.update { $0.moveFails = true }

        await #expect(throws: ScriptedFailure.self) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }
        #expect(fixture.provider == .iCloud)

        fixture.opened?.update { $0.moveFails = false }
        #expect(try await fixture.moves.moveToService(confirmedUnder: nil) == .moved)
        #expect(fixture.log.all.filter { $0 == "icloud chooseProvider tableproSync" }.count == 2)
        #expect(fixture.provider == .tableproSync)
    }

    // E2E F40: a Mac whose last iCloud pass cannot run never moves without the person's word, and moves once given it.
    @Test("A last iCloud pass that fails leaves the move to the person, who can go ahead with what this Mac holds", arguments: [
        ("sync.icloud.no_account", ICloudUnavailable.noAccount),
        ("sync.icloud.restricted", .restricted),
        ("sync.icloud.network", .unreachable),
        ("sync.icloud.account_temporarily_unavailable", .accountNotReady),
        ("sync.icloud.throttled", .throttled),
        ("sync.icloud.quota_exceeded", .storageFull),
        ("sync.icloud.other", .failed),
    ])
    func lastICloudPassFails(code: String, unavailable: ICloudUnavailable) async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.opened?.update { $0.moveError = Self.failure(code) }

        await #expect(throws: ProviderMoveError.lastICloudPassFailed(unavailable)) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }
        #expect(fixture.provider == .iCloud)

        let outcome = try await fixture.moves.moveToService(confirmedUnder: nil, withoutICloud: true)

        #expect(outcome == .moved)
        #expect(fixture.log.all == [
            "icloud keyState", "icloud chooseProvider tableproSync",
            "icloud keyState", "icloud moveToServiceWithoutIcloud", "provider tablepro-sync", "passesFinished",
            "tablepro-sync syncNow"
        ])
        #expect(fixture.provider == .tableproSync)
    }

    @Test("A failure that is not iCloud's stays the move's own error")
    func serviceFailureIsNotAnICloudOne() async {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.opened?.update { $0.moveError = Self.failure("sync.network") }

        let thrown = await #expect(throws: CoreError.self) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }

        guard case .Failed(let info)? = thrown else {
            Issue.record("The move did not fail with the core's error")
            return
        }
        #expect(info.code == "sync.network")
        #expect(fixture.provider == .iCloud)
    }

    @Test("iCloud left out by a profile or the license never tries the last pass, and moves once the person goes ahead")
    func iCloudLeftOut() async throws {
        let byLicense = Fixture(provider: .iCloud, open: .icloud)
        byLicense.iCloudStopReason = .licenseRequired
        let byStopReason = Fixture(provider: .iCloud, open: .icloud)
        byStopReason.iCloudStopReason = .managedPolicy
        let byProfile = Fixture(provider: .iCloud, open: .icloud)
        byProfile.snapshot = ManagedPolicySnapshot(iCloudSyncAllowed: false)
        let cases: [(Fixture, ICloudUnavailable)] = [
            (byLicense, .leftOutByLicense), (byStopReason, .leftOutByProfile), (byProfile, .leftOutByProfile)
        ]

        for (fixture, leftOut) in cases {
            #expect(fixture.moves.iCloudLeftOut == leftOut)
            await #expect(throws: ProviderMoveError.lastICloudPassFailed(leftOut)) {
                try await fixture.moves.moveToService(confirmedUnder: nil)
            }
            #expect(try await fixture.moves.moveToService(confirmedUnder: nil, withoutICloud: true) == .moved)
            #expect(!fixture.log.all.contains("icloud chooseProvider tableproSync"))
            #expect(fixture.log.all.contains("icloud moveToServiceWithoutIcloud"))
            #expect(fixture.provider == .tableproSync)
        }
        let running = Fixture(provider: .iCloud)
        #expect(running.moves.iCloudLeftOut == nil)
    }

    @Test("A profile that leaves TablePro Sync out refuses the move before anything runs")
    func moveRefusedByTheProfile() async {
        let fixture = Fixture(provider: .iCloud)
        fixture.snapshot = ManagedPolicySnapshot(personalSyncProvider: ["off", "icloud"])

        await #expect(throws: ProviderMoveError.notAllowed) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }
        #expect(fixture.log.all.isEmpty)
        #expect(fixture.provider == .iCloud)
    }

    @Test("A server that keeps no personal data refuses the move before anything runs")
    func moveRefusedByTheServer() async throws {
        let fixture = Fixture(provider: .off, open: .off)
        fixture.opened?.update {
            $0.scopes = [ScopeStatusInfo(scope: "personal", writable: true, personalSync: false, passwordSync: true, historySync: nil)]
        }
        fixture.moves.start()
        fixture.engineChanges.send()

        await #expect(throws: ProviderMoveError.serverRefusesPersonalSync) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }
        #expect(!fixture.log.all.contains("off chooseProvider tableproSync"))
    }

    @Test("A second move while one runs is refused")
    func oneMoveAtATime() async throws {
        let fixture = Fixture(provider: .off, open: .off)
        let gate = AsyncGate()
        fixture.opened?.update { $0.moveGate = gate }

        let first = Task { try await fixture.moves.moveToService(confirmedUnder: nil) == .moved }
        await gate.arrived(1)
        await #expect(throws: ProviderMoveError.inProgress) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }
        await gate.open()

        #expect(try await first.value)
    }

    @Test("Off chosen while the engine moves wins: the provider stays Off and no first pass runs")
    func offDuringAMoveWins() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        let gate = AsyncGate()
        fixture.opened?.update { $0.moveGate = gate }

        let move = Task { try await fixture.moves.moveToService(confirmedUnder: nil) == .moved }
        await gate.arrived(1)
        fixture.slice.update { $0.provider = .off }
        await gate.open()

        await #expect(throws: ProviderMoveError.superseded) {
            try await move.value
        }
        #expect(fixture.provider == .off)
        #expect(!fixture.log.all.contains("tablepro-sync syncNow"))
        // TablePro Sync's service replaces the one that moved, personal sync stops there, and it closes, so a later
        // upload opens from Off.
        #expect(fixture.log.all.suffix(2) == ["tablepro-sync chooseProvider off", "closeEngine"])
        #expect(fixture.opened == nil)
    }

    @Test("Off chosen during the move stops personal sync once the service that moved is let go")
    func supersededStopAfterTheMovedServiceGoes() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        let gate = AsyncGate()
        fixture.opened?.update {
            $0.logsClose = true
            $0.moveGate = gate
        }

        let move = Task { try await fixture.moves.moveToService(confirmedUnder: nil) == .moved }
        await gate.arrived(1)
        fixture.slice.update { $0.provider = .off }
        await gate.open()

        await #expect(throws: ProviderMoveError.superseded) {
            try await move.value
        }
        let log = fixture.log.all
        let closed = try #require(log.firstIndex(of: "icloud closed"))
        let stopped = try #require(log.firstIndex(of: "tablepro-sync chooseProvider off"))
        #expect(closed < stopped)
    }

    @Test("A profile that takes TablePro Sync away while the keys are read refuses the move")
    func policyRevokedDuringTheKeys() async {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        let gate = AsyncGate()
        fixture.opened?.update { $0.keysGate = gate }

        let move = Task { try await fixture.moves.moveToService(confirmedUnder: nil) == .moved }
        await gate.arrived(1)
        fixture.snapshot = ManagedPolicySnapshot(personalSyncProvider: ["off", "icloud"])
        await gate.open()

        await #expect(throws: ProviderMoveError.notAllowed) {
            try await move.value
        }
        #expect(!fixture.log.all.contains("icloud chooseProvider tableproSync"))
        #expect(fixture.provider == .iCloud)
    }

    // MARK: - Back to iCloud

    @Test("The move back runs on TablePro Sync's service with CloudKit open, and hands CloudKit to iCloud open")
    func moveBack() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)

        try await fixture.moves.moveToICloud(confirmedDeletions: 3, confirmedUnder: nil)

        #expect(fixture.log.all == ["passesFinished", "openCloudKit", "tablepro-sync moveToIcloud 3", "provider icloud"])
        #expect(fixture.provider == .iCloud)
        #expect(!fixture.cloudKitClosed)
    }

    @Test("The move-back plan reads iCloud with CloudKit open, which closes again after while iCloud does not run")
    func moveBackPlanOpensCloudKit() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)

        let plan = try await fixture.moves.planMoveToICloud()

        #expect(plan.icloudDeletions == 3)
        #expect(fixture.log.all == ["passesFinished", "openCloudKit", "tablepro-sync planMoveToIcloud", "closeCloudKit"])
        #expect(fixture.cloudKitClosed)
    }

    @Test("A move back that fails closes CloudKit again and stays on TablePro Sync")
    func failedMoveBack() async {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.opened?.update { $0.moveFails = true }

        await #expect(throws: ScriptedFailure.self) {
            try await fixture.moves.moveToICloud(confirmedDeletions: 3, confirmedUnder: nil)
        }

        #expect(fixture.log.all == ["passesFinished", "openCloudKit", "tablepro-sync moveToIcloud 3", "closeCloudKit"])
        #expect(fixture.provider == .tableproSync)
        #expect(fixture.cloudKitClosed)
    }

    @Test("Off chosen during the move back wins, and CloudKit closes again")
    func offDuringTheMoveBack() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        let gate = AsyncGate()
        fixture.opened?.update { $0.moveBackGate = gate }

        let move = Task { try await fixture.moves.moveToICloud(confirmedDeletions: 3, confirmedUnder: nil) }
        await gate.arrived(1)
        fixture.slice.update { $0.provider = .off }
        await gate.open()

        await #expect(throws: ProviderMoveError.superseded) {
            try await move.value
        }
        #expect(fixture.provider == .off)
        #expect(fixture.cloudKitClosed)
    }

    @Test("A profile that takes iCloud away refuses the move back")
    func moveBackRefusedByTheProfile() async {
        let fixture = Fixture(provider: .tableproSync)
        fixture.snapshot = ManagedPolicySnapshot(iCloudSyncAllowed: false)

        await #expect(throws: ProviderMoveError.notAllowed) {
            try await fixture.moves.moveToICloud(confirmedDeletions: 0, confirmedUnder: nil)
        }
        #expect(fixture.log.all.isEmpty)
    }

    // MARK: - Off

    @Test("Off from TablePro Sync tells its service")
    func offFromTableProSync() async {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)

        await fixture.moves.turnOff()

        #expect(fixture.provider == .off)
        #expect(fixture.log.all == ["provider off", "tablepro-sync chooseProvider off", "closeEngine"])
        #expect(fixture.opened == nil)
    }

    @Test("TablePro Sync, then Off, then TablePro Sync uploads again, on a service opened Off")
    func uploadAgainAfterOff() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        await fixture.moves.turnOff()

        let outcome = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(outcome == .moved)
        #expect(fixture.log.all == [
            "provider off", "tablepro-sync chooseProvider off", "closeEngine",
            "off keyState", "off chooseProvider tableproSync", "provider tablepro-sync", "tablepro-sync syncNow"
        ])
    }

    // E2E F40: a service keeps the provider it was opened for, so iCloud's would move from iCloud again.
    @Test("Off from iCloud closes iCloud's service, so the core is Off too")
    func offFromICloud() async {
        let fixture = Fixture(provider: .iCloud, open: .icloud)

        await fixture.moves.turnOff()

        #expect(fixture.log.all == ["provider off", "passesFinished", "closeEngine"])
        #expect(fixture.opened == nil)
    }

    @Test("After a failed move from iCloud, Off and then TablePro Sync is the first upload, on a service opened Off")
    func uploadAfterOffFromAFailedMove() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.opened?.update { $0.moveError = Self.failure("sync.icloud.other") }
        await #expect(throws: ProviderMoveError.lastICloudPassFailed(.failed)) {
            try await fixture.moves.moveToService(confirmedUnder: nil)
        }

        await fixture.moves.turnOff()
        let outcome = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(outcome == .moved)
        #expect(fixture.log.all == [
            "icloud keyState", "icloud chooseProvider tableproSync",
            "provider off", "passesFinished", "closeEngine",
            "off keyState", "off chooseProvider tableproSync", "provider tablepro-sync", "tablepro-sync syncNow"
        ])
    }

    @Test("An iCloud service still open with Off stored goes before the move, which then starts from Off")
    func moveFromOffLeavesAStaleICloudService() async throws {
        let fixture = Fixture(provider: .off, open: .icloud)

        _ = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(fixture.log.all == [
            "passesFinished", "closeEngine", "off keyState", "off chooseProvider tableproSync", "provider tablepro-sync",
            "tablepro-sync syncNow"
        ])
    }

    @Test("A reset to Off while TablePro Sync's service is open turns it off too")
    func resetReconcilesTheEngine() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.moves.start()

        fixture.slice.value = .default

        try await waitUntil { fixture.log.all.contains("closeEngine") }
        #expect(fixture.log.all.contains("tablepro-sync chooseProvider off"))
    }

    @Test("A profile that requires TablePro Sync leaves the Mac off and waiting for the person's upload")
    func forcedTableProSyncWaits() async throws {
        let fixture = Fixture(provider: .off)
        fixture.snapshot = ManagedPolicySnapshot(personalSyncProvider: ["tablepro-sync"])

        #expect(fixture.moves.awaitsMove)

        _ = try await fixture.moves.moveToService(confirmedUnder: nil)

        #expect(fixture.provider == .tableproSync)
        #expect(!fixture.moves.awaitsMove)
        #expect(fixture.log.all.contains("off chooseProvider tableproSync"))
    }

    @Test("A reset under a profile that requires TablePro Sync keeps a Mac that moved on it")
    func resetUnderAForcedTableProSync() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.snapshot = ManagedPolicySnapshot(personalSyncProvider: ["tablepro-sync"])
        fixture.moves.start()

        fixture.slice.value = .default

        try await waitUntil { fixture.provider == .tableproSync }
        #expect(!fixture.log.all.contains("tablepro-sync chooseProvider off"))
    }

    @Test("A profile that requires iCloud on a Mac on TablePro Sync waits for the person's move back")
    func forcedICloudWaitsForTheMoveBack() {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.snapshot = ManagedPolicySnapshot(personalSyncProvider: ["icloud"])

        #expect(fixture.moves.awaitsMoveBack)
        #expect(!fixture.moves.awaitsMove)
    }

    @Test("A profile that requires TablePro Sync on a Mac on iCloud moves from iCloud without its last pass, never uploading first")
    func forcedTableProSyncMovesFromICloud() async throws {
        let forced = ManagedPolicySnapshot(personalSyncProvider: ["tablepro-sync"])
        let settled = SyncProviderPolicy.settledProvider(.iCloud, under: forced, movesFromICloud: true)
        let fixture = Fixture(provider: settled, open: SyncProviderTag(settled))
        fixture.snapshot = forced
        fixture.iCloudStopReason = .managedPolicy

        #expect(fixture.moves.awaitsMove)
        #expect(fixture.moves.iCloudLeftOut == .leftOutByProfile)
        _ = try await fixture.moves.moveToService(confirmedUnder: nil, withoutICloud: true)

        #expect(fixture.log.all.contains("icloud moveToServiceWithoutIcloud"))
        #expect(!fixture.log.all.contains { $0.hasSuffix("chooseProvider tableproSync") })
        #expect(fixture.provider == .tableproSync)
    }

    // MARK: - A move the core holds

    @Test("A move back that stops short is told as unfinished, and cancelling it keeps TablePro Sync and syncs there")
    func unfinishedMoveBackCancelled() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.opened?.update {
            $0.moveFails = true
            $0.openMove = OpenMoveInfo(target: .icloud, done: false)
        }

        await #expect(throws: ScriptedFailure.self) {
            try await fixture.moves.moveToICloud(confirmedDeletions: 3, confirmedUnder: nil)
        }
        try await waitUntil { fixture.moves.unfinishedMoveBack }
        fixture.opened?.update { $0.moveFails = false }
        try await fixture.moves.cancelMoveBack()

        #expect(!fixture.moves.unfinishedMoveBack)
        #expect(fixture.provider == .tableproSync)
        #expect(fixture.opened?.status().provider == .tableproSync)
        #expect(Array(fixture.log.all.suffix(2)) == ["tablepro-sync chooseProvider tableproSync", "tablepro-sync syncNow"])
    }

    @Test("A read that fails, as while TablePro Sync's engine waits to start, is tried again at the next status")
    func failedOpenMoveReadIsTriedAgain() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.opened?.update {
            $0.openMoveError = Self.failure("sync.state.busy")
            $0.openMove = OpenMoveInfo(target: .icloud, done: false)
        }
        fixture.moves.start()

        fixture.engineChanges.send()
        try await waitUntil { fixture.opened?.read { $0.openMoveReads } ?? 0 >= 1 }
        fixture.opened?.update { $0.openMoveError = nil }

        // Each status change once the failed read is settled reads again.
        try await waitUntil {
            fixture.engineChanges.send()
            return fixture.moves.unfinishedMoveBack
        }
    }

    @Test("A finished move read before the person chose Off is not taken up over Off")
    func finishedMoveReadBeforeOff() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        let engine = try #require(fixture.opened)
        let gate = AsyncGate()
        engine.update {
            $0.openMove = OpenMoveInfo(target: .tableproSync, done: true)
            $0.openMoveGate = gate
        }
        fixture.moves.start()

        fixture.engineChanges.send()
        await gate.arrived(1)
        fixture.slice.update { $0.provider = .off }
        await gate.open()
        try await waitUntil { engine.read { $0.openMoveReads } >= 1 }
        await fixture.moves.turnOff()

        #expect(fixture.provider == .off)
        #expect(!fixture.log.all.contains("provider tablepro-sync"))
    }

    @Test("After the person chose Off, a finished move the next service reads is not taken up")
    func finishedMoveAfterOffStaysOff() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.moves.start()
        await fixture.moves.turnOff()
        fixture.prepare = { $0.update { $0.openMove = OpenMoveInfo(target: .tableproSync, done: true) } }
        let reopened = fixture.service(for: .off)

        fixture.engineChanges.send()
        try await waitUntil { reopened.read { $0.openMoveReads } >= 1 }
        fixture.engineChanges.send()

        #expect(fixture.provider == .off)
        #expect(!fixture.log.all.contains("provider tablepro-sync"))
    }

    @Test("A move back read as unfinished when its service opens, after a restart, waits for the person")
    func unfinishedMoveBackAfterARestart() async throws {
        let fixture = Fixture(provider: .tableproSync)
        fixture.prepare = { $0.update { $0.openMove = OpenMoveInfo(target: .icloud, done: false) } }
        fixture.moves.start()

        try await waitUntil { fixture.moves.unfinishedMoveBack }

        #expect(fixture.provider == .tableproSync)
    }

    @Test("A move the core finished while the stored provider stayed is taken up, with TablePro Sync's first pass")
    func finishedMoveTakenUp() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        fixture.opened?.update { $0.openMove = OpenMoveInfo(target: .tableproSync, done: true) }
        fixture.moves.start()

        fixture.engineChanges.send()
        try await waitUntil { fixture.log.all.contains("tablepro-sync syncNow") }

        #expect(fixture.provider == .tableproSync)
        #expect(fixture.moves.openMove == nil)
    }

    @Test("A move the core still runs is taken up once it went through, and a finished move back turns iCloud on")
    func runningMoveTakenUpOnceDone() async throws {
        let forward = Fixture(provider: .iCloud, open: .icloud)
        forward.opened?.update { $0.openMove = OpenMoveInfo(target: .tableproSync, done: false) }
        forward.moves.start()
        let back = Fixture(provider: .tableproSync, open: .tableproSync)
        back.opened?.update { $0.openMove = OpenMoveInfo(target: .icloud, done: true) }
        back.moves.start()

        forward.engineChanges.send()
        try await waitUntil { forward.moves.openMove != nil }
        let whileRunning = forward.provider
        forward.opened?.update { $0.openMove = OpenMoveInfo(target: .tableproSync, done: true) }
        forward.engineChanges.send()
        back.engineChanges.send()
        try await waitUntil { forward.provider == .tableproSync && back.provider == .iCloud }

        #expect(whileRunning == .iCloud)
        #expect(!back.log.all.contains { $0.hasSuffix("syncNow") })
    }

    // MARK: - Categories

    @Test("A category turned off reaches TablePro Sync's service")
    func categoriesReachTheOpenService() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)

        fixture.slice.update { $0.syncSQLFavorites = false }

        try await waitUntil { fixture.log.all.contains { $0.hasPrefix("tablepro-sync setCategories") } }
    }

    @Test("On iCloud the categories are the coordinator's to tell")
    func categoriesOnICloudStayWithTheCoordinator() async throws {
        let fixture = Fixture(provider: .iCloud, open: .icloud)
        // A provider change afterwards gives the main actor turns the forwarding would have taken.
        fixture.slice.update { $0.syncSQLFavorites = false }
        fixture.slice.update { $0.syncSQLFavorites = true }
        await fixture.moves.turnOff()

        #expect(!fixture.log.all.contains { $0.contains("icloud setCategories") })
    }

    @Test("On TablePro Sync passwords follow their own switch, not iCloud Keychain's")
    func passwordsOnTableProSync() {
        var settings = SyncSettings.default
        settings.syncPasswords = false
        settings.provider = .tableproSync
        #expect(SyncProviderCoordinator.categories(settings).passwords)
        settings.syncConnections = false
        #expect(!SyncProviderCoordinator.categories(settings).passwords)
    }

    // MARK: - Another account

    @Test("The choice for another account goes to the service in use, then a pass")
    func newIdentity() async throws {
        for (provider, name) in [(SyncProviderSetting.iCloud, "icloud"), (.tableproSync, "tablepro-sync")] {
            let fixture = Fixture(provider: provider)

            let plan = try await fixture.moves.planNewIdentity()
            try await fixture.moves.chooseForNewIdentity(.startEmpty, for: plan)

            #expect(plan.unsent == 2)
            #expect(fixture.log.all == [
                "\(name) planNewIdentity", "\(name) chooseForNewIdentity startEmpty acct-new", "\(name) syncNow",
            ])
        }
    }

    @Test("A plan for another account that did not read offers Try Again, which reads it and turns the choices on")
    func newIdentityReadIsTriedAgain() async {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.opened?.update { $0.newIdentityReadFailures = 2 }
        let model = SyncNewIdentityModel(moves: fixture.moves)
        let question = SyncNewIdentityNotice.message(nil)

        await model.readPlan()
        #expect(model.offersTryAgain)
        #expect(!model.canChoose)
        #expect(model.message != question)

        await model.tryAgain()
        #expect(model.offersTryAgain)

        await model.tryAgain()
        #expect(!model.offersTryAgain)
        #expect(model.canChoose)
        #expect(model.message.hasPrefix(question))
    }

    @Test("A read that fails after the pane went away still offers Try Again when the pane is back")
    func newIdentityReadFailsWhileAway() async {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.opened?.update { $0.newIdentityReadFailures = 1 }
        let model = SyncNewIdentityModel(moves: fixture.moves)

        let read = Task { await model.readPlan() }
        read.cancel()
        await read.value

        #expect(model.offersTryAgain)
    }

    @Test("Start Empty asks first when changes were never uploaded, and chooses only once confirmed")
    func startEmptyAsksBeforeLosingChanges() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        let model = SyncNewIdentityModel(moves: fixture.moves)
        await model.readPlan()

        await model.startEmpty()
        let asked = try #require(model.pendingStartEmpty)
        #expect(asked.unsent == 2)
        #expect(SyncNewIdentityNotice.startEmptyMessage(asked).contains("2"))
        #expect(!fixture.log.all.contains { $0.contains("chooseForNewIdentity") })

        await model.choose(.startEmpty, for: asked)
        #expect(fixture.log.all.contains("tablepro-sync chooseForNewIdentity startEmpty acct-new"))
    }

    @Test("Start Empty with everything uploaded, and Move My Data, ask nothing")
    func choicesThatLoseNothingAskNothing() async {
        let uploaded = Fixture(provider: .tableproSync, open: .tableproSync)
        uploaded.opened?.update { $0.newIdentityUnsent = 0 }
        let empty = SyncNewIdentityModel(moves: uploaded.moves)
        await empty.readPlan()
        await empty.startEmpty()

        let unsent = Fixture(provider: .tableproSync, open: .tableproSync)
        let move = SyncNewIdentityModel(moves: unsent.moves)
        await move.readPlan()
        await move.moveMyData()

        #expect(empty.pendingStartEmpty == nil)
        #expect(uploaded.log.all.contains("tablepro-sync chooseForNewIdentity startEmpty acct-new"))
        #expect(move.pendingStartEmpty == nil)
        #expect(unsent.log.all.contains("tablepro-sync chooseForNewIdentity moveMyData acct-new"))
    }

    @Test("A choice that failed says why, and reads the plan again so it can be made again")
    func aFailedChoiceKeepsItsReason() async {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        fixture.opened?.update { $0.newIdentityChoiceError = Self.failure("sync.changed") }
        let model = SyncNewIdentityModel(moves: fixture.moves)
        await model.readPlan()

        await model.moveMyData()

        #expect(model.message == ProviderMoves.message(forCode: "sync.changed"))
        #expect(model.canChoose)
        #expect(!model.offersTryAgain)
    }

    // MARK: - iCloud data

    @Test("Deleting the iCloud data opens CloudKit for the call and closes it after")
    func deleteICloudData() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)

        #expect(fixture.moves.offersICloudDataDeletion)
        try await fixture.moves.deleteICloudData()

        #expect(fixture.log.all == ["passesFinished", "openCloudKit", "tablepro-sync deleteIcloudZone", "closeCloudKit"])
    }

    @Test("A profile that takes iCloud away while the deletion waits keeps CloudKit closed and deletes nothing")
    func policyRevokedBeforeCloudKitOpens() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        let gate = AsyncGate()
        fixture.passesGate = gate

        let deletion = Task { try await fixture.moves.deleteICloudData() }
        await gate.arrived(1)
        fixture.snapshot = ManagedPolicySnapshot(iCloudSyncAllowed: false)
        await gate.open()

        await #expect(throws: ProviderMoveError.notAllowed) {
            try await deletion.value
        }
        #expect(!fixture.log.all.contains("openCloudKit"))
        #expect(!fixture.log.all.contains("tablepro-sync deleteIcloudZone"))
        #expect(fixture.cloudKitClosed)
    }

    @Test("The iCloud data stays while this Mac syncs with iCloud, and once the organization takes iCloud away")
    func deleteICloudDataRefused() async {
        let onICloud = Fixture(provider: .iCloud)
        let managed = Fixture(provider: .off)
        managed.snapshot = ManagedPolicySnapshot(iCloudSyncAllowed: false)

        for fixture in [onICloud, managed] {
            #expect(!fixture.moves.offersICloudDataDeletion)
            await #expect(throws: ProviderMoveError.notAllowed) {
                try await fixture.moves.deleteICloudData()
            }
            #expect(fixture.log.all.isEmpty)
        }
    }

    // MARK: - Server policies

    @Test("The scopes come from the open service, and only a personal scope with its switch off refuses")
    func serverScopes() async throws {
        let fixture = Fixture(provider: .tableproSync, open: .tableproSync)
        let scopes = [
            ScopeStatusInfo(scope: "personal", writable: true, personalSync: true, passwordSync: false, historySync: nil),
            ScopeStatusInfo(scope: "history", writable: true, personalSync: true, passwordSync: nil, historySync: false),
        ]
        fixture.opened?.update { $0.scopes = scopes }
        fixture.moves.start()

        fixture.engineChanges.send()

        #expect(fixture.moves.scopes == scopes)
        #expect(!ProviderMoves.refusesPersonalSync(scopes))
        #expect(ProviderMoves.refusesPersonalSync([
            ScopeStatusInfo(scope: "personal", writable: true, personalSync: false, passwordSync: nil, historySync: nil)
        ]))
        #expect(!ProviderMoves.refusesPersonalSync([]))
    }

    // MARK: - Words

    @Test("A license key's refusal asks for the account's own sign-in, never to sign in again")
    func licenseKeyRefusalIsItsOwn() {
        let message = ProviderMoves.message(forCode: "sync.interactive_sign_in_required")

        #expect(message.contains("license key"))
        #expect(message != ProviderMoves.message(forCode: "sync.signed_out"))
    }

    @Test("The engine's codes map to words that never name the engine", arguments: [
        "sync.network", "sync.locked", "sync.update_needed", "sync.account_choice", "sync.license_expired", "sync.signed_out",
        "sync.unimplemented"
    ])
    func messagesForCodes(code: String) {
        let message = ProviderMoves.message(forCode: code)
        #expect(!message.isEmpty)
        #expect(!message.contains(code))
    }

    @Test("An account that waits for an update or a choice says so, never to approve this Mac or to try again", arguments: [
        "sync.update_needed", "sync.account_choice"
    ])
    func waitsForThePerson(code: String) {
        let message = ProviderMoves.message(forCode: code)

        #expect(message != ProviderMoves.message(forCode: "sync.locked"))
        #expect(message != ProviderMoves.message(forCode: ""))
        #expect(message == TeamKeysFailureText.message(code: code))
    }

    @Test("An iCloud code names its reason, never the move's catch-all", arguments: [
        "sync.icloud.no_account", "sync.icloud.restricted", "sync.icloud.network", "sync.icloud.other",
        "sync.icloud.throttled", "sync.icloud.account_temporarily_unavailable", "sync.icloud.quota_exceeded"
    ])
    func iCloudCodesNameTheReason(code: String) {
        let message = ProviderMoves.message(forCode: code)

        #expect(message == ICloudUnavailable(code: code)?.reason)
        #expect(message != ProviderMoves.message(forCode: ""))
        #expect(
            ProviderMoves.message(for: ProviderMoveError.lastICloudPassFailed(.leftOutByLicense))
                == ICloudUnavailable.leftOutByLicense.reason
        )
    }

    @Test("An iCloud wait or an iCloud account that is not ready is never worded as being offline")
    func iCloudWaitIsNotOffline() {
        let throttled = ProviderMoves.message(forCode: "sync.icloud.throttled")
        let notReady = ProviderMoves.message(forCode: "sync.icloud.account_temporarily_unavailable")
        let offline = ProviderMoves.message(forCode: "sync.icloud.network")

        #expect(throttled == String(localized: "iCloud asked this Mac to wait. Try again in a minute."))
        #expect(notReady == String(localized: "iCloud is not ready on this Mac yet."))
        #expect(offline == String(localized: "iCloud cannot be reached."))
        #expect(ProviderMoves.message(for: ProviderMoveError.lastICloudPassFailed(.throttled)) == throttled)
        #expect(ProviderMoves.message(for: ProviderMoveError.lastICloudPassFailed(.accountNotReady)) == notReady)
        // The Settings notice for the same account state opens with the same words.
        let notice = SyncStatusPresentation(.blocked(.accountNotReady)).notice?.message
        #expect(notice?.hasPrefix(notReady) == true)
    }

    @Test("Full iCloud storage during a move says so, never that the sync did not finish")
    func iCloudStorageFullNamesItself() {
        let full = ProviderMoves.message(forCode: "sync.icloud.quota_exceeded")

        #expect(full == String(localized: "TablePro cannot upload changes until there is space in iCloud."))
        #expect(full != ProviderMoves.message(forCode: "sync.icloud.other"))
        #expect(ProviderMoves.message(for: ProviderMoveError.lastICloudPassFailed(.storageFull)) == full)
        // Settings reads the same code as storage full, and its notice opens with the same words.
        #expect(SyncEngineRules.error(forProblem: "sync.icloud.quota_exceeded") == .blocked(.storageFull))
        let notice = SyncStatusPresentation(.blocked(.storageFull)).notice?.message
        #expect(notice?.hasPrefix(full) == true)
    }

    // Core ADR 0105: a newer build's state file is kept for it, so the Mac says to update, never that it failed.
    @Test("A sync state a newer TablePro wrote asks for an update")
    func newerStateAsksForAnUpdate() {
        #expect(ProviderMoves.message(forCode: "sync.state.newer_format") == String(
            localized: "A newer version of TablePro last used this Mac's sync data. Update TablePro to sync again."
        ))
    }

    // Core ADR 0114, Capability.
    @Test("A server without sealed records asks for its update")
    func serverTooOldAsksForAnUpdate() {
        #expect(ProviderMoves.message(forCode: "sync.server_too_old") == String(
            localized: "The server needs an update before it can sync this Mac's library. Your data stays on this Mac."
        ))
    }

    // E2E O9: the server answered, so a Mac it asked to wait is online.
    @Test("A wait the server named is never worded as being offline", arguments: [
        "sync.rate_limited", "sync.restore_check_unavailable"
    ])
    func serverWaitIsNotOffline(code: String) {
        let message = ProviderMoves.message(forCode: code)

        #expect(message == String(
            localized: "TablePro Sync asked this Mac to wait. Your data stays on this Mac; try again in a minute."
        ))
        #expect(message != ProviderMoves.message(forCode: "sync.network"))
    }

    @Test("A server error is not worded as being offline")
    func serverErrorIsNotOffline() {
        #expect(ProviderMoves.message(forCode: "sync.server") == ProviderMoves.message(forCode: ""))
        #expect(ProviderMoves.message(forCode: "sync.server") != ProviderMoves.message(forCode: "sync.network"))
    }

    // E2E F33: approval can't help a removed Mac, so its words are its own.
    @Test("A removed Mac is told it was removed, not to ask for approval")
    func removedMacHasItsOwnWords() {
        let removed = ProviderMoves.message(forCode: "sync.device_removed")

        #expect(removed == String(localized: "This Mac was removed from your account. Sign in again to use TablePro Sync here."))
        #expect(removed != ProviderMoves.message(forCode: "sync.device_not_approved"))
    }
}

// The core engine as both the iCloud coordinator and the moves drive it, one per provider it is opened for, so the
// handoff runs through the real coordinator and engine host.
private final class CoordinatedEngine: SyncEngine, SyncMoveEngine, @unchecked Sendable {
    let opened: SyncProviderTag
    private let state: OSAllocatedUnfairLock<(provider: SyncProviderTag, calls: [String])>
    private let listener: any SyncListener

    init(opened: SyncProviderTag, listener: any SyncListener) {
        self.opened = opened
        self.listener = listener
        state = OSAllocatedUnfairLock(uncheckedState: (opened, []))
    }

    var calls: [String] {
        state.withLockUnchecked { $0.calls }
    }

    private func record(_ call: String, provider: SyncProviderTag? = nil) {
        state.withLockUnchecked {
            if let provider {
                $0.provider = provider
            }
            $0.calls.append(call)
        }
        listener.statusChanged()
    }

    func status() -> SyncStatusInfo {
        SyncStatusInfo(
            provider: state.withLockUnchecked { $0.provider },
            phase: .idle,
            lastPassMs: nil,
            lastSyncedMs: nil,
            problem: nil,
            waitingApprovals: 0,
            conflicts: 0,
            held: 0,
            queuedChanges: 0,
            unsynced: .zero
        )
    }

    func scopeStatuses() -> [ScopeStatusInfo] { [] }
    func syncNow(why: PassReasonTag) async throws { record("sync") }
    func wake(why: PassReasonTag) { record("wake \(why)") }
    func syncKeysNow() async throws { record("sync keys") }
    func chooseProvider(provider: SyncProviderTag) async throws { record("choose \(provider)", provider: provider) }
    func setCategories(categories: SyncCategoriesArg) async throws {}
    func recordHostChanges(kind: String, written: [String], deleted: [String]) async throws {}
    func uploadAgain() async throws {}
    func icloudAccount() -> String? { nil }
    func serviceAccount() -> String? { nil }
    func flushLegacyMarks() async throws {}
    func close() async throws {}
    func keyState() async throws -> KeyStateInfo { .approved(av: 1, keyDevice: "DEVICE") }
    func planMoveToService() async throws -> MovePlanInfo { MovePlanInfo(records: 1, localConnections: 0, turnedOff: 0, secretsToSeal: 0) }
    func moveToService() async throws { record("move to service") }
    func moveToServiceWithoutIcloud() async throws { record("move to service without iCloud") }
    func planMoveToIcloud() async throws -> MoveBackPlanInfo { MoveBackPlanInfo(icloudDeletions: 0) }
    func moveToIcloud(confirmedDeletions: UInt64) async throws { record("move to iCloud") }
    func planNewIdentity() async throws -> NewIdentityPlanInfo { NewIdentityPlanInfo(unsent: 0, account: "") }
    func chooseForNewIdentity(choice: NewIdentityChoiceTag, account: String) async throws {}
    func deleteIcloudZone() async throws {}
    func openMove() async throws -> OpenMoveInfo? { nil }
}

@MainActor
private final class Services {
    var all: [CoordinatedEngine] = []

    func first(_ provider: SyncProviderTag) -> CoordinatedEngine? {
        all.first { $0.opened == provider }
    }
}

// The real coordinator, engine host and moves over coordinated engines. `opening` runs before each service opens.
@MainActor
private final class Coordinated {
    let suite: EphemeralDefaults
    let services: Services
    let transport: CloudKitCoreTransport
    let host: SyncEngineHost
    let slice: SettingsSlice<SyncSettings>
    let coordinator: SyncProviderCoordinator
    let moves: ProviderMoves

    init(provider: SyncProviderSetting, opening: @escaping @MainActor (SyncProviderTag) async -> Void = { _ in }) throws {
        let suite = try EphemeralDefaults("ProviderMovesCoordinatorTests")
        let services = Services()
        let transport = CloudKitCoreTransport(database: FakeCloudKitDatabase())
        let host = SyncEngineHost(transport: transport) { provider, listener in
            await opening(provider)
            let engine = CoordinatedEngine(opened: provider, listener: listener)
            services.all.append(engine)
            return engine
        }
        var initial = SyncSettings.default
        initial.provider = provider
        let slice = SettingsSlice(initial)
        let coordinator = SyncProviderCoordinator(
            host: host,
            loadSettings: { slice.value },
            licenseGate: { nil },
            policyGate: { nil },
            policyChanges: Empty().eraseToAnyPublisher(),
            licenseChanges: Empty().eraseToAnyPublisher(),
            journal: SyncHostJournal(),
            makeNetworkMonitor: { nil },
            metadata: SyncMetadataStorage(userDefaults: suite.defaults),
            pushRegistrar: .inert,
            activationClock: ManualClock(),
            notificationCenter: NotificationCenter()
        )
        // As AppSettingsManager's commit does.
        slice.attach { old, new in
            guard old.enabled != new.enabled else { return }
            if new.enabled {
                coordinator.enableSync()
            } else {
                coordinator.disableSync()
            }
        }
        let moves = ProviderMoves(
            host: ProviderMoveHost(
                engine: { provider in
                    guard let engine = try await host.engine(for: provider) as? any SyncMoveEngine else {
                        throw ProviderMoveError.engineUnavailable
                    }
                    return engine
                },
                openedEngine: { provider in host.openedEngine(for: provider) as? any SyncMoveEngine },
                engineChanges: host.statusChanges.eraseToAnyPublisher(),
                iCloudRuns: { coordinator.syncStatus.isEnabled },
                passesFinished: { await coordinator.passesFinished() },
                cloudKit: CloudKitReach(
                    isClosed: { transport.isClosed },
                    open: { transport.open() },
                    close: { transport.close() }
                ),
                policy: { ManagedPolicySnapshot() },
                session: { nil },
                closeEngine: { host.close() }
            ),
            settings: slice
        )
        self.suite = suite
        self.services = services
        self.transport = transport
        self.host = host
        self.slice = slice
        self.coordinator = coordinator
        self.moves = moves
    }
}

@MainActor
struct ProviderMovesCoordinatorTests {
    @Test("From a running iCloud the move runs on iCloud's service, and TablePro Sync's takes the first pass and no Off")
    func moveFromICloudThroughTheCoordinator() async throws {
        let setup = try Coordinated(provider: .iCloud)
        setup.coordinator.start()
        await setup.coordinator.passesFinished()

        #expect(try await setup.moves.moveToService(confirmedUnder: nil) == .moved)
        await setup.coordinator.passesFinished()

        let iCloud = try #require(setup.services.first(.icloud))
        let service = try #require(setup.services.first(.tableproSync))
        #expect(iCloud.calls.contains("choose tableproSync"))
        // The coordinator's Off as iCloud stops goes to iCloud's service only, never to the one the move opened.
        #expect(service.calls == ["sync"])
        #expect(service.status().provider == .tableproSync)
        #expect(setup.transport.isClosed)
        #expect(setup.slice.value.provider == .tableproSync)
    }

    // Codex review of E2E F40: closing iCloud's service under a pass that waits for it only opens another.
    @Test("Off while a pass opens iCloud's service closes it once the pass ends, and opens no other")
    func offWhileAPassOpensICloud() async throws {
        let gate = AsyncGate()
        let setup = try Coordinated(provider: .iCloud) { provider in
            if provider == .icloud {
                await gate.wait()
            }
        }
        setup.moves.start()
        setup.coordinator.start()
        await gate.arrived(1)

        setup.slice.update { $0.provider = .off }
        await gate.open()
        await setup.coordinator.passesFinished()

        try await waitUntil { setup.host.openedEngine(for: .off) != nil && setup.host.openedEngine(for: .icloud) == nil }
        #expect(setup.services.all.map { $0.opened } == [.icloud, .off])
    }
}
