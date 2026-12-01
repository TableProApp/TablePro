//
//  SyncEngineHost.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI
import TableProSyncTransport

// The core's sync service as the provider coordinator drives it, so its tests run over a fake engine.
nonisolated protocol SyncEngine: AnyObject, Sendable {
    func status() -> SyncStatusInfo
    func syncNow(why: PassReasonTag) async throws
    func wake(why: PassReasonTag)
    func chooseProvider(provider: SyncProviderTag) async throws
    func setCategories(categories: SyncCategoriesArg) async throws
    func recordHostChanges(kind: String, written: [String], deleted: [String]) async throws
    func uploadAgain() async throws
    func icloudAccount() -> String?
    func serviceAccount() -> String?
    func flushLegacyMarks() async throws
    func close() async throws
}

extension SyncService: SyncEngine {}

// The open service is not the core's, so no key flow runs on it.
struct KeyServiceUnavailable: Error {}

// The app's one core sync service (core ADR 0054), opened on first use on the core that holds the stores, with the
// CloudKit transport and the Swift engine's metadata. Its listener only signals, and the signal reaches the main actor.
@MainActor
final class SyncEngineHost {
    static let shared = SyncEngineHost.live()
    // The iCloud account whose state file the engine used last, handed back at the next open so a switch made while the
    // app was closed removes that account's file. Its own key: `lastAccountId` is the downgrade mirror's.
    nonisolated static let icloudAccountKey = "com.TablePro.sync.engineICloudAccount"
    // The TablePro Sync sign-in whose state file the engine used last, handed back at the next open so another account
    // or server waits for the person's choice instead of taking this one's state.
    nonisolated static let serviceAccountKey = "com.TablePro.sync.engineServiceAccount"
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "SyncEngineHost")

    let transport: CloudKitCoreTransport
    let statusChanges = PassthroughSubject<Void, Never>()
    let keyChanges = PassthroughSubject<Void, Never>()
    // The set of pulled values waiting for the person changed, after a pass or a decision.
    let approvalsChanged = PassthroughSubject<Void, Never>()
    // A sign-in change opened the service again, which takes no choice the old one was told.
    let reopened = PassthroughSubject<Void, Never>()
    private let open: @MainActor (SyncProviderTag, any SyncListener) async throws -> any SyncEngine
    private let keepICloudAccount: @MainActor (String?) -> Void
    private let keepServiceAccount: @MainActor (String?) -> Void
    private typealias Opening = (
        provider: SyncProviderTag, signIn: Int, index: Int, task: Task<any SyncEngine, any Error>
    )
    private var opening: Opening?
    private var opened: (provider: SyncProviderTag, engine: any SyncEngine)?
    // Each sign-in, sign-out or switch, so an open that began under the one before is never kept.
    private var signIn = 0
    // Each open started, so a reopen tells a caller's newer choice from an open that was out before it.
    private var opens = 0
    private var signInObserver: AnyCancellable?
    // Each closed service's flush of the marks it still held and its close, which a quit waits for.
    private var retiring: [UUID: Task<Void, Never>] = [:]

    // A pass also moves the count of records waiting, which the status carries.
    var approvalChanges: AnyPublisher<Void, Never> {
        statusChanges.merge(with: approvalsChanged).eraseToAnyPublisher()
    }

    func openedEngine(for provider: SyncProviderTag) -> (any SyncEngine)? {
        guard let opened, Self.serves(opened.provider, provider) else { return nil }
        return opened.engine
    }

    init(
        transport: CloudKitCoreTransport,
        keepICloudAccount: @escaping @MainActor (String?) -> Void = { _ in },
        keepServiceAccount: @escaping @MainActor (String?) -> Void = { _ in },
        signInChanges: AnyPublisher<Void, Never> = Empty().eraseToAnyPublisher(),
        open: @escaping @MainActor (SyncProviderTag, any SyncListener) async throws -> any SyncEngine
    ) {
        self.transport = transport
        self.keepICloudAccount = keepICloudAccount
        self.keepServiceAccount = keepServiceAccount
        self.open = open
        signInObserver = signInChanges.sink { [weak self] in self?.signInChanged() }
    }

    // TablePro Sync and the key flows stay bound to the sign-in the service opened with, and refuse once it ends, so
    // the service closes and opens again for the same provider: one opened for iCloud keeps the downgrade mirror's
    // writer, Off included. The old one goes once its calls in flight and its flush end; the iCloud engine of the new
    // one waits for its state file meanwhile.
    private func signInChanged() {
        signIn += 1
        guard let provider = opened?.provider ?? opening?.provider else { return }
        if let old = opened?.engine {
            retire(old)
        }
        opened = nil
        let asked = opens
        Task { [weak self] in
            guard await self?.reopen(provider, after: asked) == true else { return }
            self?.reopened.send()
        }
    }

    // The provider the closed service served opens again, unless a caller asked for iCloud's or TablePro Sync's after
    // the change, which is the newer choice: a reopen that waited behind that open never replaces it. A read of the
    // account's keys or teams asks for any service, and gives way to the reopen as before.
    private func reopen(_ provider: SyncProviderTag, after asked: Int) async -> Bool {
        var asked = asked
        while true {
            if let opened {
                if Self.serves(opened.provider, provider) {
                    return true
                }
                if opened.provider != .off {
                    return false
                }
            }
            let current: Opening
            if let opening {
                if opening.index > asked, opening.provider != .off, !Self.serves(opening.provider, provider) {
                    return false
                }
                current = opening
            } else {
                current = startOpening(provider)
                asked = current.index
            }
            let result = await current.task.result
            if opening?.task == current.task {
                opening = nil
            }
            if case .failure = result, current.signIn == signIn, Self.serves(current.provider, provider) {
                return false
            }
        }
    }

    // Once the quit is decided: a service opened now would hold writes no flush waits for.
    func stopReopening() {
        signInObserver = nil
    }

    // At the quit, once its marks went: no pass of the open service runs into the exit.
    func closeOpened() async {
        guard let engine = opened?.engine else { return }
        do {
            try await engine.close()
        } catch {
            Self.logger.error("The open service did not close: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    // The previous stable's marks for every write the closed services were told, one closed meanwhile included.
    func flushRetired() async {
        while let entry = retiring.first {
            await entry.value.value
            retiring[entry.key] = nil
        }
    }

    // The open service goes, flushed and closed, and one opens Off in its place, so the team scopes and the keys go on
    // syncing; a caller for another provider opens its own.
    func close() {
        guard let old = opened?.engine else { return }
        retire(old)
        opened = nil
        Task { [weak self] in
            guard (try? await self?.engine(for: .off)) != nil else { return }
            self?.reopened.send()
        }
    }

    // A caller may still hold the old service, so it closes explicitly: no pass of it runs after, and it holds the state
    // files the one opened in its place needs only until that caller lets go.
    private func retire(_ engine: any SyncEngine) {
        let id = UUID()
        retiring[id] = Task { [weak self] in
            do {
                try await engine.flushLegacyMarks()
            } catch {
                Self.logger.error("A closed service's marks did not flush: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            }
            do {
                try await engine.close()
            } catch {
                Self.logger.error("A service the app let go did not close: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            }
            self?.retiring[id] = nil
        }
    }

    func rememberICloudAccount() {
        guard let opened else { return }
        keepICloudAccount(opened.engine.icloudAccount())
    }

    // The provider is fixed when the service opens, and one opened Off refuses every provider call, so iCloud turned
    // on after that opens a new service in its place. One opened for iCloud is kept when iCloud stops, and told Off. A
    // failed open is tried again by the next caller.
    func engine(for provider: SyncProviderTag) async throws -> any SyncEngine {
        while true {
            if let opened, Self.serves(opened.provider, provider) {
                return opened.engine
            }
            let current = opening ?? startOpening(provider)
            let result = await current.task.result
            if opening?.task == current.task {
                opening = nil
            }
            if case .failure(let error) = result, current.signIn == signIn, Self.serves(current.provider, provider) {
                throw error
            }
        }
    }

    // The service for what lives on TablePro Sync whatever the personal provider is: the account's keys and its team
    // scopes (core ADR 0054, Providers, and 0056, What the server stores). The open service serves them whichever
    // provider it was opened for; with none open, one opens Off.
    func accountScopesEngine() async throws -> any SyncEngine {
        try await engine(for: .off)
    }

    // The service the key engine runs on.
    func keyService() async throws -> SyncService {
        guard let service = try await accountScopesEngine() as? SyncService else { throw KeyServiceUnavailable() }
        return service
    }

    // The service opened for this provider, or for any with nil, once an open of one in flight ends. It never opens one.
    func existingEngine(for provider: SyncProviderTag?) async -> (any SyncEngine)? {
        while let opening, provider == nil || opening.provider == provider {
            _ = await opening.task.result
            if self.opening?.task == opening.task {
                self.opening = nil
            }
        }
        guard let opened, provider == nil || opened.provider == provider else { return nil }
        return opened.engine
    }

    // One service holds the state file at a time: the open one goes before another provider's opens, so no caller is
    // handed it once the switch began (E2E F17).
    private func startOpening(_ provider: SyncProviderTag) -> Opening {
        if let old = opened?.engine {
            retire(old)
            opened = nil
        }
        let started = signIn
        opens += 1
        let index = opens
        let task = Task { [weak self, open, listener = SyncEngineListener(host: self)] in
            let engine = try await open(provider, listener)
            if let self, signIn == started {
                opened = (provider, engine)
                keepServiceAccount(engine.serviceAccount())
                // Its launch pass may have signalled before it was in place, when no one could read it.
                statusChanges.send()
            }
            return engine
        }
        opening = (provider, started, index, task)
        return (provider, started, index, task)
    }

    private static func serves(_ opened: SyncProviderTag, _ wanted: SyncProviderTag) -> Bool {
        opened == wanted || wanted == .off
    }

    fileprivate func listenerSignalled(keys: Bool) {
        if keys {
            keyChanges.send()
        } else {
            // The sign-in the state file follows changes once the person chooses for another account.
            if let opened {
                keepServiceAccount(opened.engine.serviceAccount())
            }
            statusChanges.send()
        }
    }

    // The categories through the coordinator's one rule, so an open and a later change tell the engine the same.
    nonisolated static func openConfig(
        provider: SyncProviderTag,
        settings: SyncSettings,
        icloudAccount: String?,
        serviceAccount: String? = nil,
        routePublisher: UUID? = nil
    ) -> SyncConfig {
        SyncConfig(
            platform: .macos,
            provider: provider,
            categories: SyncProviderCoordinator.categories(settings),
            icloudAccount: icloudAccount,
            serviceAccount: serviceAccount,
            routePublisher: routePublisher?.uuidString
        )
    }

    // The account is optional, since iCloud needs none (core ADR 0054, Providers).
    private static func live() -> SyncEngineHost {
        let environment = AppStorageEnvironment.shared
        let transport = environment.deviceProfile == nil
            ? CloudKitCoreTransport()
            : CloudKitCoreTransport(database: SignedOutCloudKitDatabase())
        let mirror = LegacySyncMetadataMirror(
            metadata: .appDefault,
            recordCache: SyncProviderCoordinator.makeRecordCache()
        )
        let defaults = environment.defaults
        let settingsHost = HostSettingsBridge.live()
        let deviceStore = KeychainDeviceStore(
            items: environment.deviceItems,
            accessGroup: KeychainHelper.resolveAccessGroup()
        )
        let syncedSecrets = KeychainSyncedSecrets(keychain: environment.keychain)
        return SyncEngineHost(
            transport: transport,
            keepICloudAccount: { account in
                guard defaults.string(forKey: icloudAccountKey) != account else { return }
                defaults.set(account, forKey: icloudAccountKey)
            },
            keepServiceAccount: { account in
                guard defaults.string(forKey: serviceAccountKey) != account else { return }
                defaults.set(account, forKey: serviceAccountKey)
            },
            signInChanges: AccountServices.shared.events.map { _ in }.eraseToAnyPublisher(),
            open: { provider, listener in
                let settings = AppSettingsStorage.shared.loadSync()
                // The sign-in comes from the account's local restore, never from a refresh still waiting on the server,
                // so a Mac on TablePro Sync opens its engine and shows its last sync while the server is out of reach.
                await AccountServices.shared.waitUntilRestored()
                let account = await AccountServices.shared.syncAccount?.accountService()
                return try await CoreStoreHost.shared.core().openSync(
                    config: openConfig(
                        provider: provider,
                        settings: settings,
                        icloudAccount: defaults.string(forKey: icloudAccountKey),
                        serviceAccount: defaults.string(forKey: serviceAccountKey),
                        routePublisher: ConnectionStorage.shared.sshRoutePublisherId
                    ),
                    account: account,
                    cloudkit: transport,
                    settings: settingsHost,
                    deviceStore: deviceStore,
                    legacyMirror: mirror,
                    syncedSecrets: syncedSecrets,
                    listener: listener
                )
            }
        )
    }
}

// Called on a core runtime thread: it only schedules the read on the main actor (core ADR 0002).
nonisolated private final class SyncEngineListener: SyncListener, @unchecked Sendable {
    private weak var host: SyncEngineHost?

    @MainActor
    init(host: SyncEngineHost) {
        self.host = host
    }

    func statusChanged() {
        Task { @MainActor [weak host] in host?.listenerSignalled(keys: false) }
    }

    func keysChanged() {
        Task { @MainActor [weak host] in host?.listenerSignalled(keys: true) }
    }

    func approvalsChanged() {
        Task { @MainActor [weak host] in host?.approvalsChanged.send() }
    }
}
