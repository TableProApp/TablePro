//
//  MoveBetweenProviders.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI
import TableProSyncTransport

internal enum ProviderMoveError: Error, Equatable {
    // The configuration profile leaves the provider out (core ADR 0055).
    case notAllowed
    case inProgress
    case engineUnavailable
    // The person or a profile chose a provider again while the move waited.
    case superseded
    // The server this Mac is signed in to keeps no personal data (core ADR 0051, Policies).
    case serverRefusesPersonalSync
    // The account signed in or out after the person confirmed the move, so the open service may serve another one.
    case signInChanged
    // The move from iCloud could not make its last iCloud pass. It goes ahead without one only once the person agrees.
    case lastICloudPassFailed(ICloudUnavailable)
}

// Why the last iCloud pass of a move to TablePro Sync does not run. Without it, what other devices changed on iCloud
// since this Mac's last iCloud sync stays there; everything this Mac holds still moves.
internal enum ICloudUnavailable: Equatable {
    // iCloud does not run on this Mac, so the pass never can.
    case leftOutByProfile
    case leftOutByLicense
    case noAccount
    case restricted
    case accountNotReady
    case storageFull
    case throttled
    case unreachable
    case failed

    // The engine's iCloud codes; nil for a failure that is not iCloud's.
    init?(code: String) {
        guard code.hasPrefix("sync.icloud.") else { return nil }
        switch code {
        case "sync.icloud.no_account":
            self = .noAccount
        case "sync.icloud.restricted":
            self = .restricted
        case "sync.icloud.account_temporarily_unavailable":
            self = .accountNotReady
        case "sync.icloud.quota_exceeded":
            self = .storageFull
        // iCloud answered and named a wait, so this Mac is online.
        case "sync.icloud.throttled":
            self = .throttled
        case "sync.icloud.network":
            self = .unreachable
        default:
            self = .failed
        }
    }

    init?(_ error: any Error) {
        guard let error = error as? CoreError, case .Failed(let info) = error else { return nil }
        self.init(code: info.code)
    }

    var reason: String {
        switch self {
        case .leftOutByProfile:
            String(localized: "Your organization does not allow iCloud on this Mac.")
        case .leftOutByLicense:
            String(localized: "Your license does not include iCloud Sync on this Mac.")
        case .noAccount:
            String(localized: "This Mac is not signed in to iCloud.")
        case .restricted:
            String(localized: "iCloud is restricted on this Mac.")
        case .accountNotReady:
            String(localized: "iCloud is not ready on this Mac yet.")
        case .storageFull:
            String(localized: "TablePro cannot upload changes until there is space in iCloud.")
        case .throttled:
            String(localized: "iCloud asked this Mac to wait. Try again in a minute.")
        case .unreachable:
            String(localized: "iCloud cannot be reached.")
        case .failed:
            String(localized: "Syncing with iCloud did not finish.")
        }
    }
}

internal enum MoveToServiceOutcome: Equatable {
    case moved
    // Nothing personal goes up before this Mac holds the account's keys (core ADR 0056).
    case needsKeys(KeyStateInfo)
}

// The app pieces a move touches: the core's sync service, opened for one provider at a time, the iCloud coordinator and
// its CloudKit transport.
internal struct ProviderMoveHost {
    var engine: @MainActor (SyncProviderTag) async throws -> any SyncMoveEngine
    var openedEngine: @MainActor (SyncProviderTag) -> (any SyncMoveEngine)?
    var engineChanges: AnyPublisher<Void, Never>
    var keyChanges: AnyPublisher<Void, Never> = Empty().eraseToAnyPublisher()
    var keyState: @MainActor () async throws -> KeyStateInfo? = { nil }
    var iCloudRuns: @MainActor () -> Bool
    // Why the coordinator keeps iCloud stopped here; nil while it runs.
    var iCloudStopReason: @MainActor () -> DisableReason? = { nil }
    var passesFinished: @MainActor () async -> Void
    var cloudKit: CloudKitReach
    var policy: @MainActor () -> ManagedPolicySnapshot
    var session: @MainActor () -> String?
    // Closes the open service, so the next one opens for the provider stored then.
    var closeEngine: @MainActor () -> Void = {}
}

internal struct CloudKitReach {
    var isClosed: @MainActor () -> Bool
    var open: @MainActor () -> Void
    var close: @MainActor () -> Void
}

// Moves this Mac's personal data between iCloud and TablePro Sync (core ADR 0054, Moving between providers), and keeps
// the open service on Off whenever the stored provider says Off, after a reset or an import too. Each call goes to
// the service opened for the provider in use, as the core runs a move: the move to TablePro Sync runs on iCloud's and
// stops iCloud itself after its last pass, the move back runs on TablePro Sync's. The stored provider changes once a
// move returns, and the next open follows it.
@MainActor
internal final class ProviderMoves: ObservableObject {
    static let shared = ProviderMoves()
    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "ProviderMoves")

    @Published private(set) var engineStatus: SyncStatusInfo?
    // The scopes the service read last, with the server's switches (core ADR 0051, Policies). Empty until it has read them.
    @Published private(set) var scopes: [ScopeStatusInfo] = []
    // A move this Mac started that the core holds and the stored provider has not taken up (core ADR 0054, Moving
    // between providers). One that went through is taken up as it is read; an open move back waits for the person.
    @Published private(set) var openMove: OpenMoveInfo?
    @Published private(set) var keyState: KeyStateInfo?

    private let makeHost: () -> ProviderMoveHost
    private lazy var host = makeHost()
    private let settings: SettingsSlice<SyncSettings>
    private var observers: Set<AnyCancellable> = []
    private var providerWatch: AnyCancellable?
    private var categoriesWatch: AnyCancellable?
    private var isMoving = false
    private var reconciling: Task<Void, Never>?
    private var openMoveRead: Task<Void, Never>?
    private var readsOpenMoveAgain = false
    private var keyRead: Task<Void, Never>?
    private var readsKeysAgain = false
    // A service the host installs after its first pass already signalled the keys is read when it opens.
    private weak var keysReadOn: (any SyncMoveEngine)?
    // The service the move was last read on: each service that opens is read once, and read again while a move is open.
    private weak var openMoveReadOn: (any SyncMoveEngine)?
    // Each provider choice the moves did not write themselves, so a move that waited on one gives way to it.
    private var choice = 0
    private var writesProvider = false

    init(
        host: @escaping @autoclosure () -> ProviderMoveHost = .live,
        settings: SettingsSlice<SyncSettings> = AppSettingsManager.shared.syncSlice
    ) {
        makeHost = host
        self.settings = settings
        // Settings are written on the main thread, and the count has to move before the write returns.
        providerWatch = settings.publisher
            .map(\.provider)
            .removeDuplicates()
            .dropFirst()
            .sink { [weak self] _ in
                guard let self else { return }
                if !writesProvider {
                    choice += 1
                }
                Task { @MainActor [weak self] in self?.reconcile() }
            }
        // iCloud's service hears the categories from the coordinator; any other open service hears them here.
        categoriesWatch = settings.publisher
            .map(SyncProviderCoordinator.categories)
            .removeDuplicates()
            .dropFirst()
            .sink { [weak self] categories in
                Task { @MainActor [weak self] in await self?.tell(categories) }
            }
    }

    private func tell(_ categories: SyncCategoriesArg) async {
        guard settings.value.provider != .iCloud, host.openedEngine(.icloud) == nil, let engine = host.openedEngine(.off)
        else { return }
        do {
            try await engine.setCategories(categories: categories)
        } catch {
            Self.logger.error("The engine did not take the categories: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    // A Mac on TablePro Sync opens the engine at launch, whose scheduler then polls the service.
    func start() {
        guard observers.isEmpty else { return }
        host.engineChanges
            .sink { [weak self] in self?.engineChanged() }
            .store(in: &observers)
        host.keyChanges
            .sink { [weak self] in self?.readKeyState() }
            .store(in: &observers)
        guard settings.value.provider == .tableproSync else { return }
        Task { [weak self] in
            await self?.openEngine()
        }
    }

    func openEngine() async {
        do {
            _ = try await host.engine(current)
        } catch {
            Self.logger.error("The sync engine did not open: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
        engineChanged()
    }

    var choices: PersonalSyncChoices {
        SyncProviderPolicy.choices(host.policy())
    }

    // The profile requires TablePro Sync and this Mac has not moved to it yet.
    var awaitsMove: Bool {
        choices.forced == .tableproSync && settings.value.provider != .tableproSync
    }

    // The profile requires iCloud and this Mac's data is on TablePro Sync: the move back waits for the person, who
    // confirms what it deletes on iCloud.
    var awaitsMoveBack: Bool {
        choices.forced == .icloud && settings.value.provider == .tableproSync
    }

    // A move back to iCloud stopped short: personal data rests on TablePro Sync until the person resumes it or cancels
    // it, after a restart too.
    var unfinishedMoveBack: Bool {
        settings.value.provider == .tableproSync && openMove?.target == .icloud && openMove?.done == false
    }

    private var current: SyncProviderTag {
        SyncProviderTag(settings.value.provider)
    }

    // iCloud does not run on this Mac, so a move from it can never make its last iCloud pass.
    var iCloudLeftOut: ICloudUnavailable? {
        guard choices.providers.contains(.icloud) else { return .leftOutByProfile }
        switch host.iCloudStopReason() {
        case .managedPolicy:
            return .leftOutByProfile
        case .licenseRequired, .licenseExpired, .licenseUnverified:
            return .leftOutByLicense
        case .userDisabled, nil:
            return nil
        }
    }

    // MARK: - To TablePro Sync

    func keyState() async throws -> KeyStateInfo {
        try await host.engine(current).keyState()
    }

    func planMoveToService() async throws -> MovePlanInfo {
        try await host.engine(current).planMoveToService()
    }

    // From iCloud the core runs the last iCloud pass and stops iCloud on this Mac itself, so the coordinator keeps
    // CloudKit open until the move returns; only then does the stored provider change, which stops the coordinator. A
    // last pass that cannot run fails as `lastICloudPassFailed`, and `withoutICloud` is the person's word to move
    // without it. From Off it is the first upload, the server's copy winning a conflict. A move that fails keeps the
    // stored provider where it was, so Try Again goes on from there.
    // `session` is the sign-in the person confirmed the move under; the move goes nowhere once another holds the account.
    func moveToService(confirmedUnder session: String?, withoutICloud: Bool = false) async throws -> MoveToServiceOutcome {
        guard host.session() == session else { throw ProviderMoveError.signInChanged }
        guard choices.providers.contains(.tableproSync) else { throw ProviderMoveError.notAllowed }
        guard !Self.refusesPersonalSync(scopes) else { throw ProviderMoveError.serverRefusesPersonalSync }
        let asked = choice
        return try await exclusively {
            // TablePro Sync's service waits for the state file the service that moved still holds, so each step after
            // the move runs once that one is let go.
            switch try await moveOnOpenService(asked, confirmedUnder: session, withoutICloud: withoutICloud) {
            case .needsKeys(let keys):
                return .needsKeys(keys)
            case .superseded:
                await stopPersonalSyncAfterSupersededMove()
                throw ProviderMoveError.superseded
            case .moved:
                await firstPass(asked)
                return .moved
            }
        }
    }

    private enum OpenServiceMove {
        case moved
        case needsKeys(KeyStateInfo)
        case superseded
    }

    private func moveOnOpenService(
        _ asked: Int,
        confirmedUnder session: String?,
        withoutICloud: Bool
    ) async throws -> OpenServiceMove {
        let from = current
        await leaveICloudService()
        let engine = try await host.engine(from)
        let keys = try await readKeys(on: engine)
        try ensureCurrent(asked)
        guard case .approved = keys else { return .needsKeys(keys) }
        // The profile is read again in the same turn as the call, and the core checks it as well. From iCloud the core
        // moves, from Off it makes the first upload.
        guard choices.providers.contains(.tableproSync) else { throw ProviderMoveError.notAllowed }
        guard host.session() == session else { throw ProviderMoveError.signInChanged }
        if from == .icloud {
            try await moveFromICloud(on: engine, withoutICloud: withoutICloud)
        } else {
            try await engine.chooseProvider(provider: .tableproSync)
        }
        guard choice == asked else { return .superseded }
        setProvider(.tableproSync)
        if from == .icloud {
            // Stopping iCloud has the coordinator tell the service it holds Off. That service is still the open one
            // until TablePro Sync's has opened, which takes a call into the core, so the Off goes to iCloud's.
            await host.passesFinished()
        }
        return .moved
    }

    // A service that has not read the key kinds yet, as one a sign-in just opened again, reads them in one key pass, so
    // the person is not asked to check again for what that pass would say.
    private func readKeys(on engine: any SyncMoveEngine) async throws -> KeyStateInfo {
        let keys = try await engine.keyState()
        guard case .unknown = keys else { return keys }
        do {
            try await engine.syncKeysNow()
        } catch {
            Self.logger.notice("The key pass before the move did not run: \(error.publicLogShape, privacy: .public)")
            return keys
        }
        return try await engine.keyState()
    }

    // The last pass runs first unless the person chose to go on without it (E2E F40).
    private func moveFromICloud(on engine: any SyncMoveEngine, withoutICloud: Bool) async throws {
        if withoutICloud {
            try await engine.moveToServiceWithoutIcloud()
            return
        }
        if let leftOut = iCloudLeftOut {
            throw ProviderMoveError.lastICloudPassFailed(leftOut)
        }
        do {
            try await engine.chooseProvider(provider: .tableproSync)
        } catch {
            guard let unavailable = ICloudUnavailable(error) else { throw error }
            Self.logger.notice("The last iCloud pass did not run: \(error.publicLogShape, privacy: .public)")
            throw ProviderMoveError.lastICloudPassFailed(unavailable)
        }
    }

    // The core put personal data on TablePro Sync in the service that moved, which a choice made meanwhile overrides.
    // Opening TablePro Sync's service replaces that one, and Off then stops personal sync there; another provider is
    // the coordinator's to open.
    private func stopPersonalSyncAfterSupersededMove() async {
        guard settings.value.provider == .off else { return }
        do {
            let engine = try await host.engine(.tableproSync)
            try await engine.chooseProvider(provider: .off)
            closeIfOpen(engine)
        } catch {
            Self.logger.error("The moved service did not stop: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
        engineChanged()
    }

    // A service opened for TablePro Sync keeps that provider for its life and takes choosing it again as done, so once
    // it is told Off it closes, and a later upload opens a new one from Off, where choosing TablePro Sync uploads.
    private func closeIfOpen(_ engine: any SyncMoveEngine) {
        if host.openedEngine(.off) === engine {
            host.closeEngine()
        }
    }

    // The first pass on the service the stored provider opens now. A choice made meanwhile wins over it.
    private func firstPass(_ asked: Int) async {
        guard choice == asked, settings.value.provider == .tableproSync else { return }
        do {
            try await host.engine(.tableproSync).syncNow(why: .person)
        } catch {
            Self.logger.error("The first TablePro Sync pass failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
        engineChanged()
    }

    // MARK: - Back to iCloud

    // The plan reads the iCloud account and fetches the records it would delete, so CloudKit opens for it as for the
    // move.
    func planMoveToICloud() async throws -> MoveBackPlanInfo {
        let engine = try await host.engine(.tableproSync)
        return try await withCloudKit(choice) {
            try await engine.planMoveToIcloud()
        }
    }

    // The move back fetches and deletes on CloudKit while iCloud is still off here, so the transport opens for it.
    // iCloud then turns on as it does today, once the core is done.
    // `session` is the sign-in the person confirmed the count under; its service is the one the move may run on.
    func moveToICloud(confirmedDeletions: UInt64, confirmedUnder session: String?) async throws {
        guard host.session() == session else { throw ProviderMoveError.signInChanged }
        guard choices.providers.contains(.icloud) else { throw ProviderMoveError.notAllowed }
        let asked = choice
        try await exclusively {
            let engine = try await host.engine(.tableproSync)
            guard host.session() == session else { throw ProviderMoveError.signInChanged }
            do {
                // iCloud turns on before CloudKit would close again, so the coordinator takes the transport over open.
                try await withCloudKit(asked) {
                    try await engine.moveToIcloud(confirmedDeletions: confirmedDeletions)
                    guard choice == asked else {
                        throw ProviderMoveError.superseded
                    }
                    setProvider(.iCloud)
                }
            } catch {
                // One that stopped once its row was written keeps personal data resting until the person decides.
                readOpenMove(on: engine)
                throw error
            }
            openMove = nil
            engineChanged()
        }
    }

    // The person cancels a move back that stopped short: the core ends it, and personal data stays on TablePro Sync and
    // syncs there again. What it already deleted on iCloud stays deleted there, as the person confirmed.
    func cancelMoveBack() async throws {
        guard settings.value.provider == .tableproSync else { return }
        guard choices.providers.contains(.tableproSync) else { throw ProviderMoveError.notAllowed }
        let asked = choice
        try await exclusively {
            let engine = try await host.engine(.tableproSync)
            try await engine.chooseProvider(provider: .tableproSync)
            openMove = nil
            await firstPass(asked)
        }
    }

    // MARK: - Off

    func turnOff() async {
        settings.update { $0.provider = .off }
        reconcile()
        await reconciling?.value
    }

    // MARK: - Another account or server

    // What the prompt for another account shows, and the account its answer names back.
    func planNewIdentity() async throws -> NewIdentityPlanInfo {
        try await host.engine(current).planNewIdentity()
    }

    // The answer names the prompt's account, so one given for an account signed out meanwhile is refused.
    func chooseForNewIdentity(_ choice: NewIdentityChoiceTag, for plan: NewIdentityPlanInfo) async throws {
        let engine = try await host.engine(current)
        try await engine.chooseForNewIdentity(choice: choice, account: plan.account)
        engineChanged()
        try await engine.syncNow(why: .person)
    }

    // MARK: - Passes

    func syncNow() async throws {
        try await host.engine(current).syncNow(why: .person)
        engineChanged()
    }

    // MARK: - iCloud data

    // The zone stays after a move until the person deletes it. Never while this Mac syncs with iCloud, and never once
    // the organization takes iCloud away: then no request reaches CloudKit.
    nonisolated static func offersICloudDataDeletion(
        _ provider: SyncProviderSetting,
        under snapshot: ManagedPolicySnapshot
    ) -> Bool {
        provider != .iCloud && SyncProviderPolicy.choices(snapshot).providers.contains(.icloud)
    }

    var offersICloudDataDeletion: Bool {
        Self.offersICloudDataDeletion(settings.value.provider, under: host.policy())
    }

    func deleteICloudData() async throws {
        guard offersICloudDataDeletion else { throw ProviderMoveError.notAllowed }
        let asked = choice
        try await exclusively {
            let engine = try await host.engine(current)
            try await withCloudKit(asked) {
                guard settings.value.provider != .iCloud else { throw ProviderMoveError.notAllowed }
                try await engine.deleteIcloudZone()
            }
            engineChanged()
        }
    }

    // MARK: - Server policies

    // A server whose `personalSync` switch is off takes no personal data while this Mac is signed in to it. The stored
    // provider stays, so the device picks up again when the switch comes back on (core ADR 0051, Policies; 0055).
    nonisolated static func refusesPersonalSync(_ scopes: [ScopeStatusInfo]) -> Bool {
        scopes.first { $0.scope == "personal" }?.personalSync == false
    }

    // MARK: - Engine

    private func engineChanged() {
        let engine = host.openedEngine(.off)
        engineStatus = engine?.status()
        scopes = engine?.scopeStatuses() ?? []
        if let engine, openMove != nil || openMoveReadOn !== engine {
            readOpenMove(on: engine)
        }
        if engine !== keysReadOn {
            readKeyState()
        }
        reconcile()
    }

    // One read at a time so an older answer never lands last; the core signals once its first pass reads the keys.
    private func readKeyState() {
        guard keyRead == nil else {
            readsKeysAgain = true
            return
        }
        keyRead = Task { [weak self] in
            while let self {
                readsKeysAgain = false
                let engine = host.openedEngine(.off)
                keysReadOn = engine
                do {
                    let read = try await host.keyState()
                    // An answer from a service that closed meanwhile belongs to it.
                    if host.openedEngine(.off) === engine {
                        keyState = read
                    } else {
                        readsKeysAgain = true
                    }
                } catch {
                    // The core signals only a change, so the next status reads again.
                    keysReadOn = nil
                    Self.logger.debug("The key state was not read: \(error.publicLogShape, privacy: .public)")
                }
                guard readsKeysAgain else { break }
            }
            self?.keyRead = nil
        }
    }

    // One read at a time; one asked for meanwhile runs after it, on the service open then. A read that fails keeps what
    // the last one found, and the next status reads again. One a provider choice overtook is dropped: the person's
    // choice stands over a move read before it.
    private func readOpenMove(on engine: any SyncMoveEngine) {
        openMoveReadOn = engine
        guard openMoveRead == nil else {
            readsOpenMoveAgain = true
            return
        }
        let asked = choice
        openMoveRead = Task { [weak self] in
            let read: Result<OpenMoveInfo?, any Error>
            do {
                read = .success(try await engine.openMove())
            } catch {
                read = .failure(error)
            }
            guard let self else { return }
            openMoveRead = nil
            switch read {
            case .success where choice != asked:
                break
            case .success(let move):
                if host.openedEngine(.off) === engine {
                    takeUp(move, asked: asked)
                }
            case .failure(let error):
                Self.logger.error("The open move was not read: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
                if openMoveReadOn === engine {
                    openMoveReadOn = nil
                }
            }
            if readsOpenMoveAgain, let current = host.openedEngine(.off) {
                readsOpenMoveAgain = false
                readOpenMove(on: current)
            }
        }
    }

    // A move that went through while the stored provider stayed, as when the app quit between the two or the core
    // finished one a restart cut short as sync opened, is taken up now. A move running here takes up its own, and a
    // provider chosen since launch stands over a move found finished after it.
    private func takeUp(_ move: OpenMoveInfo?, asked: Int) {
        guard let move, move.done else {
            openMove = move
            return
        }
        guard !isMoving else { return }
        openMove = nil
        guard asked == 0 else { return }
        let target = SyncProviderSetting(move.target)
        guard settings.value.provider != target else { return }
        Self.logger.notice("A move the core finished is taken up: \(target.rawValue, privacy: .public)")
        setProvider(target)
        guard target == .tableproSync else { return }
        Task { [weak self] in
            await self?.host.passesFinished()
            await self?.firstPass(asked)
        }
    }

    // Off is the person's word, so a service still on iCloud or TablePro Sync stops. A stored TablePro Sync the engine
    // has not moved to waits for the person's confirmation, and a stored iCloud is the coordinator's.
    private func reconcile() {
        guard reconciling == nil, !isMoving, settings.value.provider == .off else { return }
        if host.openedEngine(.icloud) != nil {
            reconciling = Task { [weak self] in
                await self?.leaveICloudService()
                guard let self else { return }
                reconciling = nil
                engineStatus = host.openedEngine(.off)?.status()
            }
            return
        }
        guard let engine = host.openedEngine(.tableproSync), engine.status().provider == .tableproSync else { return }
        // A profile that requires TablePro Sync keeps a Mac that moved on it, so a reset or an import does not take it off.
        guard choices.providers.contains(.off) else {
            setProvider(.tableproSync)
            return
        }
        reconciling = Task { [weak self] in
            do {
                try await engine.chooseProvider(provider: .off)
            } catch {
                Self.logger.error("The engine did not take TablePro Sync off: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            }
            guard let self else { return }
            closeIfOpen(engine)
            reconciling = nil
            engineStatus = host.openedEngine(.off)?.status()
        }
    }

    // A service keeps the provider it was opened for, and the core moves from that one, so with Off stored one opened for
    // iCloud goes and one opens Off in its place: a later move to TablePro Sync is the first upload (E2E F40). It goes
    // once the coordinator's passes end: a pass that began before Off waits for iCloud's service, and would open
    // another in its place.
    private func leaveICloudService() async {
        guard settings.value.provider == .off, host.openedEngine(.icloud) != nil else { return }
        await host.passesFinished()
        guard settings.value.provider == .off, host.openedEngine(.icloud) != nil else { return }
        host.closeEngine()
    }

    // An Off that arrived during the operation is applied once it ends.
    private func exclusively<T>(_ body: () async throws -> T) async throws -> T {
        guard !isMoving else { throw ProviderMoveError.inProgress }
        isMoving = true
        defer {
            isMoving = false
            reconcile()
        }
        await reconciling?.value
        return try await body()
    }

    private func setProvider(_ provider: SyncProviderSetting) {
        writesProvider = true
        defer { writesProvider = false }
        settings.update { $0.provider = provider }
    }

    private func ensureCurrent(_ asked: Int) throws {
        guard choice == asked else { throw ProviderMoveError.superseded }
    }

    // Opened only when iCloud does not run here, and closed again after, so the coordinator's own rules hold. The
    // profile and the choice are read in the same turn as the open; a profile that takes iCloud away later makes the
    // coordinator close the transport, which ends the call.
    private func withCloudKit<T>(_ asked: Int, _ body: () async throws -> T) async throws -> T {
        await host.passesFinished()
        try ensureCurrent(asked)
        guard choices.providers.contains(.icloud) else { throw ProviderMoveError.notAllowed }
        let reached = host.cloudKit.isClosed()
        if reached {
            host.cloudKit.open()
        }
        defer {
            if reached, !host.iCloudRuns() {
                host.cloudKit.close()
            }
        }
        return try await body()
    }
}

extension ProviderMoves {
    // The engine's own words never reach the screen; its code goes to the log.
    nonisolated static func message(for error: any Error) -> String {
        if let error = error as? ProviderMoveError {
            switch error {
            case .notAllowed:
                return String(localized: "Your organization does not allow this on this Mac.")
            case .inProgress:
                return String(localized: "Another change to how this Mac syncs is still running.")
            case .serverRefusesPersonalSync:
                return String(localized: "Your server does not keep personal data, so this Mac cannot sync it there.")
            case .superseded:
                return String(localized: "How this Mac syncs changed while this ran, so it stopped.")
            case .signInChanged:
                return String(localized: "Your TablePro account changed, so nothing moved. Start again to see what this account gets.")
            case .lastICloudPassFailed(let unavailable):
                return unavailable.reason
            case .engineUnavailable:
                return message(forCode: "")
            }
        }
        if let error = error as? CoreError, case .Failed(let info) = error {
            return message(forCode: info.code)
        }
        return message(forCode: "")
    }

    nonisolated static func message(forCode code: String) -> String {
        if let unavailable = ICloudUnavailable(code: code) {
            return unavailable.reason
        }
        switch code {
        case "sync.device_removed":
            return String(localized: "This Mac was removed from your account. Sign in again to use TablePro Sync here.")
        case "sync.locked", "sync.not_allowed", "sync.device_not_approved":
            return String(localized: "This Mac cannot read your account's keys. Approve it from another device, or use your recovery key.")
        case "sync.update_needed":
            return AccountKeysText.lockMessage(.updateNeeded)
        case "sync.account_choice":
            return TeamKeysFailureText.accountChoice
        case "sync.network", "account.unreachable":
            return String(localized: "TablePro Sync cannot be reached. Your data stays on this Mac; try again once you are online.")
        // The server answered and named a wait (core ADR 0051, Rate limits), so this Mac is online.
        case "sync.rate_limited", "sync.restore_check_unavailable":
            return String(localized: "TablePro Sync asked this Mac to wait. Your data stays on this Mac; try again in a minute.")
        case "sync.feature_required", "sync.license_expired", "sync.seat_required":
            return String(localized: "Your account no longer includes TablePro Sync uploads. Your data stays on this Mac.")
        case "sync.signed_out":
            return String(localized: "Sign in to your TablePro account again, then try again.")
        case "sync.interactive_sign_in_required":
            return String(localized: "This Mac signed in with a license key. Sign in to your TablePro account in Settings > Account, then try again.")
        case "sync.changed":
            return String(localized: "This changed while you were deciding. Look again, then choose.")
        // A server without sealed records takes none of this Mac's library (core ADR 0114, Capability).
        case "sync.server_too_old":
            return String(localized: "The server needs an update before it can sync this Mac's library. Your data stays on this Mac.")
        // Kept as it is for the newer build (core ADR 0105).
        case "sync.state.newer_format":
            return String(localized: "A newer version of TablePro last used this Mac's sync data. Update TablePro to sync again.")
        default:
            return String(localized: "TablePro Sync could not finish. Your data stays on this Mac; try again later.")
        }
    }
}

extension ProviderMoveHost {
    @MainActor
    static var live: ProviderMoveHost {
        let engines = SyncEngineHost.shared
        let coordinator = SyncProviderCoordinator.shared
        return ProviderMoveHost(
            engine: { provider in
                // The one `SyncService` the app holds for that provider.
                guard let engine = try await engines.engine(for: provider) as? any SyncMoveEngine else {
                    throw ProviderMoveError.engineUnavailable
                }
                return engine
            },
            openedEngine: { provider in engines.openedEngine(for: provider) as? any SyncMoveEngine },
            engineChanges: engines.statusChanges.eraseToAnyPublisher(),
            keyChanges: engines.keyChanges.eraseToAnyPublisher(),
            keyState: { try await (engines.openedEngine(for: .off) as? any SyncMoveEngine)?.keyState() },
            iCloudRuns: { coordinator.syncStatus.isEnabled },
            iCloudStopReason: {
                guard case .disabled(let reason) = coordinator.syncStatus else { return nil }
                return reason
            },
            passesFinished: { await coordinator.passesFinished() },
            cloudKit: CloudKitReach(
                isClosed: { engines.transport.isClosed },
                open: { engines.transport.open() },
                close: { engines.transport.close() }
            ),
            policy: { ManagedPolicyCenter.shared.snapshot },
            session: { FeatureAccess.shared.state.sessionID },
            closeEngine: { engines.close() }
        )
    }
}
