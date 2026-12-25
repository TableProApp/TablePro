import Foundation
import Observation
import os
import TableProConnectionLibrary
import TableProDatabase
import TableProLogRedaction
import TableProModels
import TableProPluginKit
import TableProSQLGrammar

// What a window shows of its connection: the model's, or what it showed when the session moved under an unsaved edit.
struct ConnectionSnapshot {
    let state: ConnectionSessionState
    let catalog: ConnectionCatalog
}

struct ConnectionFailure {
    let error: any Error
    let title: String
    // A failed read that a redial repeats needs no alert once the redial lands.
    let redialRepeats: Bool
}

// One per connection, kept while a window holds it.
final class ConnectionSessionModels {
    private struct WeakModel {
        weak var model: ConnectionSessionModel?
    }

    private var models: [UUID: WeakModel] = [:]

    func model(for connection: DatabaseConnection, appState: AppState) -> ConnectionSessionModel {
        if let existing = models[connection.id]?.model {
            existing.adopt(connection)
            return existing
        }
        let created = ConnectionSessionModel(record: connection, appState: appState)
        models[connection.id] = WeakModel(model: created)
        return created
    }

    func existing(_ connectionId: UUID) -> ConnectionSessionModel? {
        models[connectionId]?.model
    }

    func purge(_ connectionIds: Set<UUID>) {
        for connectionId in connectionIds {
            models.removeValue(forKey: connectionId)
        }
    }
}

// The session every window of one connection shows: one lifecycle, one table list, one check, one catalog reload.
// A window asks through its `ConnectionCoordinator`, which keeps what is the window's own.
@MainActor @Observable
final class ConnectionSessionModel {
    private(set) var record: DatabaseConnection
    // The library's record while a row edit holds its redial; the screen follows it, so it is observed.
    private var redialedRecord: DatabaseConnection?

    // Written only by `enter(_:)`, which refuses a step of an attempt the state no longer holds.
    private(set) var state: ConnectionSessionState = .notConnected {
        didSet { scenesSaw(ConnectionSnapshot(state: oldValue, catalog: catalog)) }
    }
    private(set) var catalog = ConnectionCatalog() {
        didSet { scenesSaw(ConnectionSnapshot(state: state, catalog: oldValue)) }
    }

    // A transaction lost with no window told yet; the next transition that lands a session reports it.
    @ObservationIgnored private var pendingLoss: SessionLoss?
    @ObservationIgnored private var seenCatalogGeneration: Int
    @ObservationIgnored private var isReloadingCatalog = false
    @ObservationIgnored private var catalogReloadRequested = false
    @ObservationIgnored private var isReloadingAfterRollBack = false
    @ObservationIgnored private var rollBackReloadRequested = false
    @ObservationIgnored private var catalogReloadHeldBack = false
    @ObservationIgnored private var isFollowing = false
    @ObservationIgnored private var followRequested = false
    @ObservationIgnored private weak var followRequester: ConnectionCoordinator?
    // Each request that moves the placement bumps it, so only the newest one lands.
    @ObservationIgnored private var placementEpoch = 0
    @ObservationIgnored private var switchesInFlight = 0
    @ObservationIgnored private var placementRestored = false
    // Why the last dial into the remembered database failed with no fallback; the next open starts from the saved one.
    @ObservationIgnored private var rememberedDialFailure: (any Error)?
    @ObservationIgnored private var scenes: [WeakScene] = []

    private let appState: AppState
    private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionSessionModel")

    typealias SessionLoss = ConnectionCoordinator.SessionLoss
    private typealias Placement = ConnectionCatalog.Placement

    private struct WeakScene {
        weak var scene: ConnectionCoordinator?
    }

    init(record: DatabaseConnection, appState: AppState) {
        self.record = record
        self.appState = appState
        seenCatalogGeneration = appState.catalogChanges.generation(for: record.id)
    }

    var connectionId: UUID { record.id }

    var session: ConnectionSession? { state.session }

    var activeDatabase: String { catalog.placement.database }
    var activeSchema: String { catalog.placement.schema }

    private var isLost: Bool {
        if case .lost = state.phase { return true }
        return false
    }

    var displayName: String {
        record.name.isEmpty ? record.host : record.name
    }

    var supportsDatabaseSwitching: Bool {
        record.type == .mysql || record.type == .mariadb ||
        record.type == .tidb || record.type == .oceanbase ||
        record.type == .postgresql || record.type == .redshift ||
        record.type == .mssql || record.type == .clickhouse ||
        record.type == .mongodb || record.type == .cloudflareD1
    }

    var supportsSchemas: Bool {
        record.type == .postgresql || record.type == .redshift ||
        record.type == .mssql || record.type == .duckdb ||
        record.type == .oracle
    }

    var qualifiesTablesWithDatabase: Bool {
        record.type == .mysql || record.type == .mariadb || record.type == .tidb || record.type == .oceanbase
    }

    private var redialsToSwitchDatabase: Bool {
        record.type == .postgresql || record.type == .redshift
    }

    // MySQL, MariaDB and TiDB sign in apart from the database; SQL Server signs contained users in to the named one.
    private var dialsRememberedDatabase: Bool {
        redialsToSwitchDatabase || record.type == .mysql || record.type == .mariadb || record.type == .tidb
    }

    var holdsRedialedRecord: Bool { redialedRecord != nil }

    // While a row edit holds the connection its session stays the one the old record opened, so a record that dials
    // another way waits whole for the redial the edit holds: every window names, labels and guards that session by the
    // record it was opened with, never by another destination's.
    func adopt(_ record: DatabaseConnection) {
        guard record.id == self.record.id else { return }
        if appState.isHeldByEditor(connectionId), !record.dialsTheSameWay(as: self.record) {
            redialedRecord = record
            return
        }
        redialedRecord = nil
        guard !record.isSameRecord(as: self.record) else { return }
        self.record = record
    }

    // The first window restores where the connection was; a later one finds the model there already.
    func restorePersistedPlacement() {
        guard !placementRestored else { return }
        placementRestored = true
        let defaults = UserDefaults.standard
        catalog.placement = Placement(
            database: defaults.string(forKey: ConnectionDefaultsKey.lastDB.name(for: connectionId)) ?? "",
            schema: defaults.string(forKey: ConnectionDefaultsKey.lastSchema.name(for: connectionId)) ?? "public"
        )
    }

    func classify(_ error: any Error, operation: String) -> AppError {
        ErrorClassifier.classify(error, context: ErrorContext(
            operation: operation,
            databaseType: record.type,
            host: record.host,
            sshEnabled: record.sshEnabled,
            signsInWithIAM: record.iamSignIn != nil
        ))
    }

    // MARK: - Windows

    func register(_ scene: ConnectionCoordinator) {
        scenes.removeAll { $0.scene == nil }
        scenes.append(WeakScene(scene: scene))
    }

    private func scenesSaw(_ old: ConnectionSnapshot) {
        for scene in scenes.compactMap(\.scene) {
            scene.sessionModelChanged(from: old)
        }
    }

    private func consumers(of attempt: ConnectionAttempt) -> [ConnectionCoordinator] {
        let live = scenes.compactMap(\.scene)
        return attempt.consumers.compactMap { id in live.first { ObjectIdentifier($0) == id } }
    }

    // The window that asked, or the next one still waiting: it answers the attempt's questions and hears its outcome.
    private func lead(of attempt: ConnectionAttempt) -> ConnectionCoordinator? {
        consumers(of: attempt).first
    }

    // True when the session the model now holds sits somewhere else than `old` showed, so an unsaved edit made there
    // would land on another table.
    func moves(from old: ConnectionSnapshot) -> Bool {
        if catalog.placement != old.catalog.placement { return true }
        guard let live = state.session, live.driver !== old.state.session?.driver else { return false }
        let moved = movedPlacement(of: live, from: old.catalog.placement, includingDatabase: true)
        return moved.database != nil || moved.schema != nil
    }

    // MARK: - Lifecycle

    @discardableResult
    private func enter(_ event: ConnectionSessionState.Event) -> Bool {
        guard let next = state.applying(event) else { return false }
        state = next
        return true
    }

    private func isCurrent(_ attempt: ConnectionAttempt) -> Bool {
        state.attempt === attempt
    }

    func connect(from scene: ConnectionCoordinator) async {
        switch state {
        case .connecting(let open, _):
            await wait(on: open, from: scene)
        case .checking(let running, _), .reconnecting(let running, _):
            await wait(on: running, from: scene)
            if case .connected = state { await attach() }
        case .connected(let held):
            if appState.connectionManager.session(for: connectionId)?.driver === held.driver {
                await attach()
            } else {
                // The session ended under every window, as the background release does to a file.
                await restoreSession(after: .whileIdle, from: scene)
            }
        case .notConnected, .failed, .lost:
            await open(from: scene)
        }
    }

    // A window that joins answers the dial's questions too, and keeps the dial when the window that asked goes.
    private func wait(on attempt: ConnectionAttempt, from scene: ConnectionCoordinator) async {
        attempt.join(scene)
        await appState.sessionRedialer.settled(connectionId, consumer: scene, prompter: scene.prompts)
        _ = await attempt.task?.value
    }

    private func open(from scene: ConnectionCoordinator) async {
        let attempt = ConnectionAttempt(.open, origin: state.openOrigin)
        attempt.join(scene)
        let wanted = catalog.placement
        placementRestored = true
        enter(.open(attempt))
        attempt.task = Task { [weak self] in
            await self?.runAttempt(attempt, restoring: wanted)
            return false
        }
        _ = await attempt.task?.value
    }

    // A window that opens on a connected session reads the lists itself, which covers every change posted before.
    private func attach() async {
        guard let session else { return }
        let generation = appState.catalogChanges.generation(for: connectionId)
        var load = await loadTables(in: supportsSchemas ? activeSchema : nil, on: session)
        if supportsDatabaseSwitching { load.databases = try? await session.driver.fetchDatabases() }
        if supportsSchemas { load.schemas = try? await session.driver.fetchSchemas() }
        if load.failure == nil, commit(load, onFailure: .keep), generation > seenCatalogGeneration {
            seenCatalogGeneration = generation
        }
        await refreshTransaction()
        appState.libraryPreferences.recordConnected(connectionId)
    }

    // The last window to leave abandons what is in flight, so the next one never joins it and waits forever.
    func leave(_ scene: ConnectionCoordinator) {
        guard let attempt = state.attempt, attempt.leave(scene) else { return }
        enter(.abandon(attempt))
        if attempt.purpose == .open { attempt.task?.cancel() }
        leaveDial()
    }

    // The record changed how it dials, so the next window opens it again.
    func reset() {
        if let redialedRecord {
            self.redialedRecord = nil
            record = redialedRecord
        }
        let attempt = state.attempt
        // What failed was the old record's dial.
        if !redialsToSwitchDatabase {
            rememberedDialFailure = nil
        }
        enter(.cancel)
        if attempt?.purpose == .open { attempt?.task?.cancel() }
        leaveDial()
    }

    private func leaveDial() {
        if appState.sessionRedialer.leave(connectionId, consumer: self) {
            appState.connectionManager.invalidateAttempt(for: connectionId)
        }
    }

    private func runAttempt(_ attempt: ConnectionAttempt, restoring wanted: Placement) async {
        // Another dial is shared once its schema is back, never torn down mid-dial.
        await appState.sessionRedialer.settled(connectionId, consumer: self, prompter: lead(of: attempt)?.prompts)
        guard isCurrent(attempt) else { return }
        if let existing = appState.connectionManager.session(for: connectionId) {
            let load = await loadTables(in: nil, on: existing)
            guard isCurrent(attempt) else { return }
            if load.failure == nil {
                let placement = adoptedPlacement(of: existing, includingDatabase: true)
                enter(.adopt(existing, by: attempt))
                commit(load, at: placement, onFailure: .keep)
                await finishOpen(attempt, restoring: wanted)
                return
            }
            if await keepsRefusingSession(existing, refused: load, by: attempt) { return }
            guard isCurrent(attempt) else { return }
            await appState.sessionRedialer.settled(connectionId, consumer: self, prompter: lead(of: attempt)?.prompts)
            guard isCurrent(attempt) else { return }
            if let live = appState.connectionManager.session(for: connectionId), live.driver !== existing.driver {
                await runAttempt(attempt, restoring: wanted)
                return
            }
            await appState.connectionManager.disconnect(connectionId)
        }

        guard isCurrent(attempt) else { return }
        await connectFresh(attempt, restoring: wanted)
    }

    // `allowSignIn` is false on the retry that follows a sign-in, so a connection that keeps
    // failing cannot put the prompt up again and again. That retry dials with the new credentials
    // rather than join a dial started without them.
    private func connectFresh(_ attempt: ConnectionAttempt, restoring wanted: Placement, allowSignIn: Bool = true) async {
        Telemetry.shared.connectionAttempted(databaseType: record.type.rawValue)

        do {
            let saved = record
            // A remembered database that never answered may hang again, so the next open starts from the saved one and
            // switches after, as opens did before. A USE engine does so after any failure it could not fall back from.
            let failedBefore = rememberedDialFailure
            rememberedDialFailure = nil
            let target = failedBefore == nil ? openTarget(restoring: wanted) : record
            let landed: OpenLanding
            var restoring = wanted
            var refused: RefusedDatabase?
            // The saved database's list then says whether the remembered one is gone, as after a refused dial.
            if let failedBefore, !redialsToSwitchDatabase, !wanted.database.isEmpty, wanted.database != saved.database {
                refused = RefusedDatabase(name: wanted.database, error: failedBefore, reportedBySwitch: true)
            }
            do {
                landed = try await dialForOpen(
                    target, schema: schemaRestored(by: target, restoring: wanted), by: attempt, joining: allowSignIn
                )
            } catch let thrown {
                let listRefused = thrown as? TableListRefused
                let error = listRefused?.error ?? thrown
                if target.database != saved.database,
                   startsNextOpenFromSaved(after: error, listRefused: listRefused != nil, by: attempt) {
                    rememberedDialFailure = error
                }
                // A sign-in is the connection's, not the database's: the saved database would fail the same way.
                guard target.database != saved.database, isCurrent(attempt),
                      listRefused != nil || blamesDatabase(error),
                      SignInOffer.method(for: error, connection: saved, secureStore: appState.secureStore) == nil
                else { throw error }
                Self.logger.warning("Failed to open remembered database \(target.database, privacy: .private(mask: .hash)): \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                // A dial that landed and then refused its table list leaves a session to tear down first.
                await appState.connectionManager.disconnect(connectionId)
                guard isCurrent(attempt) else { return }
                landed = try await dialForOpen(saved, schema: nil, by: attempt, joining: false)
                // A USE engine still moves there with USE, which says why it fails, as its open always did.
                if redialsToSwitchDatabase {
                    restoring.database = saved.database
                }
                refused = RefusedDatabase(name: target.database, error: error, reportedBySwitch: !redialsToSwitchDatabase)
            }
            guard isCurrent(attempt) else { return }
            let newSession = landed.outcome.session
            let placement = adoptedPlacement(of: newSession, includingDatabase: true)
            enter(.adopt(newSession, by: attempt))
            commit(landed.load, at: placement, onFailure: .keep)
            if landed.outcome.dialedHere {
                appState.bumpSessionRevision(connectionId)
            }
            guard await finishOpen(
                attempt,
                restoring: restoring,
                listedSchemas: landed.outcome.schemas,
                refused: refused
            ) else { return }
            Telemetry.shared.connectionSucceeded(databaseType: record.type.rawValue)
            for scene in consumers(of: attempt) {
                scene.navigateToPendingTable()
            }
        } catch let thrown {
            let error = (thrown as? TableListRefused)?.error ?? thrown
            guard isCurrent(attempt) else { return }
            var failure = error
            // A sign-in that expired is recoverable, so offer it once and retry rather than
            // leaving the user on an error screen whose only button repeats the same failure.
            if allowSignIn, let prompts = lead(of: attempt)?.prompts,
               let method = SignInOffer.method(for: error, connection: record, secureStore: appState.secureStore) {
                switch await SignInOffer.offer(method, prompts: prompts) {
                case .signedIn:
                    guard isCurrent(attempt) else { return }
                    await connectFresh(attempt, restoring: wanted, allowSignIn: false)
                    return
                case .failed(let signInError):
                    failure = signInError
                case .declined:
                    break
                }
            }
            guard isCurrent(attempt) else { return }
            enter(.fail(classify(failure, operation: "connect"), attempt))
        }
    }

    // Where the connection was, so the first table list is already the right one.
    private func openTarget(restoring wanted: Placement) -> DatabaseConnection {
        guard dialsRememberedDatabase, !wanted.database.isEmpty else { return record }
        var target = record
        target.database = wanted.database
        return target
    }

    // A remembered schema belongs to the remembered database, so the dial restores it only when it lands there.
    private func schemaRestored(by target: DatabaseConnection, restoring wanted: Placement) -> String? {
        guard supportsSchemas else { return nil }
        guard !supportsDatabaseSwitching || wanted.database.isEmpty || target.database == wanted.database else {
            return nil
        }
        return wanted.schema
    }

    private struct OpenLanding {
        let outcome: SessionRedialer.Outcome
        let load: CatalogLoad
    }

    // The database the open could not go back to, and why.
    private struct RefusedDatabase {
        let name: String
        let error: any Error
        // The open's own USE tried it again and said why that failed.
        let reportedBySwitch: Bool
    }

    nonisolated private struct TableListRefused: Error {
        let error: any Error
    }

    // A PostgreSQL dial that failed on the way, or on the credentials, fails the same way for the saved database, and
    // a second one would ask the same host key question or code again, wait out another timeout or count another failed
    // login. Those come typed, or as libpq's own English text; anything else the server answered, in whatever language
    // it speaks, may be about the database, so the open tries the saved one.
    nonisolated static func mayBlameDatabase(_ error: any Error) -> Bool {
        if error is CancellationError || error is SSHTunnelError || error is SSLHandshakeError
            || error is LocalNetworkPermissionError || error is ConnectionError || error is URLError
            || error is POSIXError {
            return false
        }
        if case PostgreSQLError.unreachable = error { return false }
        let message = error.localizedDescription.lowercased()
        return !notAboutTheDatabase.contains { message.contains($0) }
    }

    // The MySQL driver types a refused database by its code.
    private func blamesDatabase(_ error: any Error) -> Bool {
        if redialsToSwitchDatabase { return Self.mayBlameDatabase(error) }
        if case MySQLError.databaseRefused = error { return true }
        return false
    }

    // A USE engine's other failure may still be the database's on a server that numbers it its own way.
    private func startsNextOpenFromSaved(after error: any Error, listRefused: Bool, by attempt: ConnectionAttempt) -> Bool {
        if redialsToSwitchDatabase {
            if case PostgreSQLError.unreachable = error { return true }
            return false
        }
        return isCurrent(attempt) && !listRefused && !blamesDatabase(error) && !(error is CancellationError)
    }

    private nonisolated static let notAboutTheDatabase = [
        "password authentication failed", "authentication failed", "fe_sendauth", "no password supplied",
        "could not connect", "connection refused", "timeout expired", "timed out", "could not translate host name",
        "network is unreachable", "no route to host", "host is down", "software caused connection abort",
        "server closed the connection", "connection reset",
        "lost connection", "ssl error", "ssl syscall", "server does not support ssl",
    ]

    // A table list the new session refuses fails the dial, as it fails a database switch.
    private func dialForOpen(
        _ target: DatabaseConnection,
        schema: String?,
        by attempt: ConnectionAttempt,
        joining: Bool
    ) async throws -> OpenLanding {
        let outcome = try await appState.sessionRedialer.redial(
            target,
            schema: schema,
            onlyIfListed: true,
            prompter: lead(of: attempt)?.prompts,
            joining: joining,
            consumer: self,
            stillWanted: { [weak self] in self?.isCurrent(attempt) == true }
        )
        let load = await loadTables(in: nil, on: outcome.session)
        if let refusal = load.failure { throw TableListRefused(error: refusal) }
        return OpenLanding(outcome: outcome, load: load)
    }

    // The open landed where the session is; this puts it back where the connection was, through the asking window.
    // A fresh open dialed there already, so this only lists, unless that dial fell back to the saved database.
    @discardableResult
    private func finishOpen(
        _ attempt: ConnectionAttempt,
        restoring wanted: Placement,
        listedSchemas: [String]? = nil,
        refused: RefusedDatabase? = nil
    ) async -> Bool {
        let landedOn = (driver: session.map { ObjectIdentifier($0.driver) }, database: activeDatabase)
        let databases = await loadDatabases(restoring: wanted.database, from: lead(of: attempt), inside: attempt)
        if let refused {
            settleRefusedDatabase(refused, listed: databases, reportingTo: lead(of: attempt))
        }
        // The dial's schema list belongs to the session it read, which a database switch above replaces or moves.
        let stayed = session.map { ObjectIdentifier($0.driver) } == landedOn.driver && activeDatabase == landedOn.database
        await loadSchemas(restoring: wanted.schema, from: lead(of: attempt), listed: stayed ? listedSchemas : nil)
        await refreshTransaction()
        // A database restore that failed both ways left the open lost, and it stays lost.
        guard enter(.opened(attempt)) else { return false }
        appState.libraryPreferences.recordConnected(connectionId)
        reportDroppedTransaction(pendingLoss, to: lead(of: attempt))
        return true
    }

    // A database the server still lists failed to open, so the alert says why, as a failed switch does. One it no
    // longer lists is gone: the open stays quiet, as it always did for one, and forgets it so the next open skips it.
    private func settleRefusedDatabase(
        _ refused: RefusedDatabase,
        listed: [String]?,
        reportingTo scene: ConnectionCoordinator?
    ) {
        guard let listed, !listed.contains(refused.name) else {
            guard !refused.reportedBySwitch else { return }
            scene?.presentFailure(
                title: ConnectionCoordinator.switchDatabaseFailedTitle,
                message: classify(refused.error, operation: "switchDatabase").message
            )
            return
        }
        let key = ConnectionDefaultsKey.lastDB.name(for: connectionId)
        if UserDefaults.standard.string(forKey: key) == refused.name {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }

    // A transaction the server aborted refuses catalog reads, yet the session still holds the user's work.
    private func keepsRefusingSession(
        _ existing: ConnectionSession,
        refused load: CatalogLoad,
        by attempt: ConnectionAttempt
    ) async -> Bool {
        guard let refusal = load.failure, await Self.answersPing(existing.driver), isCurrent(attempt) else { return false }
        await refreshTransaction()
        guard isCurrent(attempt),
              appState.sessionTransactions.hold(for: connectionId, on: existing.driver) != nil else { return false }
        Self.logger.info("Kept a session that refused its catalog: \(LogRedaction.publicDescription(of: refusal), privacy: .public) \(refusal.localizedDescription, privacy: .private)")
        var placement = catalog.placement
        let database = sessionDatabase(of: existing)
        if supportsDatabaseSwitching, !database.isEmpty {
            placement.database = database
        }
        enter(.adopt(existing, by: attempt))
        commit(load, at: placement, onFailure: .refuse)
        enter(.opened(attempt))
        appState.libraryPreferences.recordConnected(connectionId)
        return true
    }

    // Another party ended the session the model holds, as the background release does to a file. The next
    // transition that lands a session reports what it held, whichever window asks.
    func sessionEnded(_ driver: any DatabaseDriver) {
        guard case .connected(let held) = state, held.driver === driver,
              let ended = appState.sessionTransactions.endedHold(for: connectionId, on: driver) else { return }
        if driver.holdsSuspensionBlockingResource {
            pendingLoss = ended.duringWork ? .inBackgroundAfterStatement : .inBackground
        } else {
            pendingLoss = ended.duringWork ? .duringWork : .whileIdle
        }
    }

    // MARK: - Session Check

    // True when the redial dropped a held transaction and the outcome is already settled for the user.
    @discardableResult
    func restoreSession(after loss: SessionLoss, from scene: ConnectionCoordinator) async -> Bool {
        // The check's ping would land between an import's batches; the import's own end checks the session.
        guard !appState.sessionTransactions.isHeldByImport(connectionId) else { return false }
        // One check per connection, and a statement that failed while it ran makes the loss ambiguous.
        if let running = state.check, let task = running.task {
            if loss == .duringWork { running.ambiguous = true }
            running.join(scene)
            return await task.value
        }
        guard !scene.isSwitching else { return false }
        let check = ConnectionAttempt(.redial)
        check.join(scene)
        guard enter(.check(check)) else { return false }
        let task = Task { await checkSession(check, after: loss) }
        check.task = task
        return await task.value
    }

    private func checkSession(_ check: ConnectionAttempt, after loss: SessionLoss) async -> Bool {
        let held = session
        var workWasRunning = appState.sessionTransactions.isRunningStatements(connectionId)

        switch await newerSession(than: held, during: check) {
        case .taken:
            return reportDroppedTransaction(pendingLoss, to: lead(of: check))
        case .refused:
            enter(.settle(check))
            return false
        case .none:
            break
        }
        if let held {
            if appState.connectionManager.session(for: connectionId) != nil, await Self.answersPing(held.driver) {
                enter(.settle(check))
                return false
            }
            guard isCurrent(check) else { return false }
            // Another dial can land a whole session while this ping is out.
            switch await newerSession(than: held, during: check) {
            case .taken:
                return reportDroppedTransaction(pendingLoss, to: lead(of: check))
            case .refused:
                enter(.settle(check))
                return false
            case .none:
                break
            }
        }

        workWasRunning = workWasRunning || appState.sessionTransactions.isRunningStatements(connectionId)
        let ended = appState.sessionTransactions.endedHold(for: connectionId, on: held?.driver)
        workWasRunning = workWasRunning || ended?.duringWork == true
        let heldTransaction = appState.sessionTransactions.hold(for: connectionId, on: held?.driver) != nil
            || ended != nil
        let released = ended.flatMap { releasedLoss($0, on: held, asked: loss) }
        guard enter(.dial(check)) else { return false }
        do {
            let outcome = try await appState.sessionRedialer.redial(
                dialTarget,
                schema: supportsSchemas ? activeSchema : nil,
                prompter: lead(of: check)?.prompts,
                consumer: self,
                stillWanted: { [weak self] in self?.isCurrent(check) == true }
            )
            guard isCurrent(check),
                  await takeSession(outcome.session, dialedHere: outcome.dialedHere, by: check) else { return false }
            let dropped = heldTransaction
                ? released ?? Self.settledLoss(loss, workWasRunning: workWasRunning, ambiguous: check.ambiguous)
                : pendingLoss
            return reportDroppedTransaction(dropped, to: lead(of: check))
        } catch {
            guard isCurrent(check) else { return false }
            if heldTransaction {
                pendingLoss = released
                    ?? Self.settledLoss(loss, workWasRunning: workWasRunning, ambiguous: check.ambiguous)
            }
            enter(.lose(classify(error, operation: "reconnect"), check))
            return false
        }
    }

    private static func settledLoss(_ loss: SessionLoss, workWasRunning: Bool, ambiguous: Bool) -> SessionLoss {
        workWasRunning || ambiguous ? .duringWork : loss
    }

    // The release closed the file once its running statement ended, so a later failure on the closed file decides nothing.
    private func releasedLoss(
        _ ended: SessionTransactionMonitor.EndedHold,
        on held: ConnectionSession?,
        asked loss: SessionLoss
    ) -> SessionLoss? {
        guard held?.driver.holdsSuspensionBlockingResource == true else { return nil }
        if ended.duringWork { return .inBackgroundAfterStatement }
        return loss == .duringRollBack ? .duringRollBack : .inBackground
    }

    // True when the transaction a redial ended is settled for the user.
    @discardableResult
    private func reportDroppedTransaction(_ loss: SessionLoss?, to scene: ConnectionCoordinator?) -> Bool {
        pendingLoss = nil
        guard let loss else { return false }
        appState.sessionTransactions.noteRolledBack(connectionId)
        if let message = ConnectionCoordinator.lostTransactionMessage(loss, connectionName: displayName) {
            scene?.presentFailure(title: nil, message: message)
        }
        return true
    }

    private enum NewerSession {
        case none
        case taken
        case refused
    }

    private func newerSession(than held: ConnectionSession?, during check: ConnectionAttempt) async -> NewerSession {
        // A dial in flight is not ready to share until its schema is back.
        await appState.sessionRedialer.settled(connectionId, consumer: self, prompter: lead(of: check)?.prompts)
        guard isCurrent(check),
              let live = appState.connectionManager.session(for: connectionId),
              live.driver !== held?.driver else {
            return .none
        }
        return await takeSession(live, dialedHere: false, by: check) ? .taken : .refused
    }

    private var dialTarget: DatabaseConnection {
        guard supportsDatabaseSwitching, !activeDatabase.isEmpty else { return record }
        var target = record
        target.database = activeDatabase
        return target
    }

    // `lander` is the attempt that dialed or found the session; a follow takes it with none.
    @discardableResult
    private func takeSession(
        _ newSession: ConnectionSession,
        dialedHere: Bool,
        by lander: ConnectionAttempt?,
        yieldingToBusy: Bool = false
    ) async -> Bool {
        let placementAsked = movedPlacement(of: newSession, includingDatabase: !dialedHere)
        let load = await loadTables(in: nil, on: newSession)
        if let refusal = load.failure {
            Self.logger.warning("Failed to load tables on the new session: \(LogRedaction.publicDescription(of: refusal), privacy: .public) \(refusal.localizedDescription, privacy: .private)")
        }
        if let lander, !isCurrent(lander) { return false }
        // Another switch that landed while the tables loaded made them the wrong database's.
        if yieldingToBusy,
           !canFollow || movedPlacement(of: newSession, includingDatabase: !dialedHere) != placementAsked {
            return false
        }
        // The dial restored the connection's schema; a failed restore leaves the default.
        let placement = adoptedPlacement(of: newSession, includingDatabase: !dialedHere)
        let moved = placement != catalog.placement
        guard enter(.adopt(newSession, by: lander)) else { return false }
        commit(load, at: placement, onFailure: moved ? .empty : .refuse)
        if dialedHere {
            appState.bumpSessionRevision(connectionId)
        }
        await refreshTransaction()
        return true
    }

    // A session dialed or moved elsewhere sits on that database and schema, so the lists follow it before any write
    // can name a table from the old list.
    private func adoptedPlacement(of taken: ConnectionSession, includingDatabase: Bool) -> Placement {
        let moved = movedPlacement(of: taken, includingDatabase: includingDatabase)
        return Placement(database: moved.database ?? activeDatabase, schema: moved.schema ?? activeSchema)
    }

    private func movedPlacement(
        of taken: ConnectionSession,
        from placement: Placement? = nil,
        includingDatabase: Bool
    ) -> (database: String?, schema: String?) {
        let base = placement ?? catalog.placement
        var database: String?
        if includingDatabase {
            let candidate = sessionDatabase(of: taken)
            if supportsDatabaseSwitching, !candidate.isEmpty, candidate != base.database { database = candidate }
        }
        var schema: String?
        if supportsSchemas, let current = taken.driver.currentSchema, current != base.schema { schema = current }
        return (database, schema)
    }

    private func sessionDatabase(of taken: ConnectionSession) -> String {
        guard let live = appState.connectionManager.session(for: connectionId), live.driver === taken.driver else {
            return taken.activeDatabase
        }
        return live.activeDatabase
    }

    private static func answersPing(_ driver: any DatabaseDriver) async -> Bool {
        do {
            _ = try await driver.ping()
            return true
        } catch {
            return false
        }
    }

    // MARK: - Following

    private var canFollow: Bool {
        (session != nil || isLost) && switchesInFlight == 0 && !state.isReconnecting && !state.isOpening
    }

    // The manager holds a session this model did not land, or moved its own: the lists follow it there. A follow
    // asked while the model is busy runs once it is free, so a later move is never missed.
    func follow(from scene: ConnectionCoordinator) async {
        followRequester = scene
        guard canFollow, !isFollowing else {
            followRequested = true
            return
        }
        isFollowing = true
        defer { isFollowing = false }
        repeat {
            followRequested = false
            await followOnce(from: followLead(or: scene))
        } while followRequested && canFollow
    }

    // The window that asked hears the follow's outcome only while it still shows the live session; a retired one cannot
    // answer its questions, and a pinned one's alert would describe a session it does not show.
    private func followLead(or scene: ConnectionCoordinator) -> ConnectionCoordinator {
        guard let followRequester, followRequester.showsLiveSession else { return scene }
        return followRequester
    }

    // What a busy model held back: a follow, and a catalog reload that would have read a placement in motion.
    func runHeldBackWork(from scene: ConnectionCoordinator) async {
        if followRequested, canFollow, !isFollowing {
            await follow(from: followLead(or: scene))
        }
        if catalogReloadHeldBack, switchesInFlight == 0 {
            catalogReloadHeldBack = false
            await reloadChangedCatalog()
        }
    }

    private func followOnce(from scene: ConnectionCoordinator) async {
        if isLost {
            guard appState.connectionManager.session(for: connectionId) != nil else { return }
            await restoreSession(after: .whileIdle, from: scene)
            return
        }
        await appState.sessionRedialer.settled(connectionId, consumer: scene, prompter: scene.prompts)
        guard canFollow else {
            followRequested = true
            return
        }
        guard let held = session, let live = appState.connectionManager.session(for: connectionId) else { return }
        if live.driver !== held.driver {
            guard await takeSession(live, dialedHere: false, by: nil, yieldingToBusy: true) else {
                followRequested = true
                return
            }
            reportDroppedTransaction(pendingLoss, to: scene)
            await loadSchemas(restoring: activeSchema, from: scene)
            return
        }
        let moved = movedPlacement(of: live, includingDatabase: true)
        guard moved.database != nil || moved.schema != nil else { return }
        let request = beginPlacementRequest()
        let target = Placement(database: moved.database ?? activeDatabase, schema: moved.schema ?? activeSchema)
        let load = await loadTables(in: supportsSchemas ? target.schema : nil, on: live)
        if let refusal = load.failure {
            Self.logger.warning("Failed to load tables where the session moved: \(LogRedaction.publicDescription(of: refusal), privacy: .public) \(refusal.localizedDescription, privacy: .private)")
        }
        // Another move that landed while the tables loaded made them the wrong placement's.
        guard canFollow, session?.driver === live.driver,
              movedPlacement(of: live, includingDatabase: true) == moved else {
            followRequested = true
            return
        }
        enter(.adopt(live, by: nil))
        commit(load, at: target, onFailure: .empty, for: request)
        // The next open restores where the session went, not a schema a Roll Back or a commit can still take back.
        if let schema = moved.schema, activeSchema == schema,
           appState.sessionTransactions.hold(for: connectionId, on: live.driver) == nil {
            UserDefaults.standard.set(schema, forKey: ConnectionDefaultsKey.lastSchema.name(for: connectionId))
        }
        // SQL Server lists another database's schemas.
        if moved.database != nil {
            await loadSchemas(restoring: activeSchema, from: scene)
        }
        await refreshTransaction()
    }

    // MARK: - Database / Schema Switching

    func beginSwitch() {
        switchesInFlight += 1
    }

    func endSwitch() {
        switchesInFlight -= 1
    }

    // Runs with a `USE` in flight on the shared session, in any window.
    private var databaseMoves = 0

    var isDatabaseMoving: Bool { databaseMoves > 0 }

    // Sessions that ran something a fresh connection would not have: a write, a `SET`, a `USE`, a temporary table, a
    // transaction statement. A redial lands another driver, which starts clean.
    @ObservationIgnored private var changedSessions: Set<ObjectIdentifier> = []

    func noteSessionChanged(on driver: any DatabaseDriver) {
        changedSessions.insert(ObjectIdentifier(driver))
    }

    func hasChangedSession(_ driver: any DatabaseDriver) -> Bool {
        changedSessions.contains(ObjectIdentifier(driver))
    }

    // A switch, a run with a `USE`, a dial or a session check in flight: an import admitted now could be handed a
    // session that is about to move or be replaced.
    var isMovingSession: Bool {
        switchesInFlight > 0 || databaseMoves > 0 || state.check != nil || state.isReconnecting || state.isOpening
    }

    func beginDatabaseMove() {
        databaseMoves += 1
    }

    func endDatabaseMove() {
        databaseMoves = max(0, databaseMoves - 1)
    }

    private func beginPlacementRequest() -> Int {
        placementEpoch += 1
        return placementEpoch
    }

    // Every door that moves the session refuses while an import holds it: a `USE` would land between its batches, and a
    // PostgreSQL redial would tear its session down.
    private var importRefusal: ConnectionFailure? {
        guard appState.sessionTransactions.isHeldByImport(connectionId) else { return nil }
        return ConnectionFailure(error: SessionHeldByImport(), title: ConnectionCoordinator.switchDatabaseFailedTitle, redialRepeats: false)
    }

    func switchDatabase(
        to name: String,
        from scene: ConnectionCoordinator,
        inside open: ConnectionAttempt?
    ) async -> ConnectionFailure? {
        if let importRefusal { return importRefusal }
        let failure: ConnectionFailure?
        if redialsToSwitchDatabase {
            await reconnectWithDatabase(name, from: scene, inside: open)
            failure = nil
        } else {
            failure = await useDatabase(name)
        }
        await refreshTransaction()
        appState.bumpSessionRevision(connectionId)
        return failure
    }

    // SQL Server lists another database's schemas; a redial already read them on its new session. It runs once the
    // switch ends, so restoring a schema there is not refused as a switch in flight.
    func loadSchemasAfterSwitch(to name: String, from scene: ConnectionCoordinator) async {
        guard !redialsToSwitchDatabase, activeDatabase == name else { return }
        await loadSchemas(restoring: activeSchema, from: scene)
    }

    private func useDatabase(_ name: String) async -> ConnectionFailure? {
        let request = beginPlacementRequest()
        do {
            try await appState.connectionManager.switchDatabase(connectionId, to: name)
        } catch {
            return ConnectionFailure(error: error, title: ConnectionCoordinator.switchDatabaseFailedTitle, redialRepeats: false)
        }
        if let freshSession = appState.connectionManager.session(for: connectionId) {
            enter(.adopt(freshSession, by: nil))
        }
        UserDefaults.standard.set(name, forKey: ConnectionDefaultsKey.lastDB.name(for: connectionId))
        guard let session else { return nil }
        let load = await loadTables(in: nil, on: session)
        // The session is on the new database either way, so a refused list empties until a reload can read it.
        commit(load, at: Placement(database: name, schema: activeSchema), onFailure: .empty, for: request)
        guard let refusal = load.failure else { return nil }
        return ConnectionFailure(error: refusal, title: ConnectionCoordinator.refreshTablesFailedTitle, redialRepeats: true)
    }

    // Inside its open the switch is the open's step; otherwise it is an attempt of its own, which no older step outlives.
    private func beginDatabaseSwitch(from scene: ConnectionCoordinator, inside open: ConnectionAttempt?) -> ConnectionAttempt? {
        if let open {
            return enter(.teardown(open)) ? open : nil
        }
        let attempt = ConnectionAttempt(.switchDatabase)
        attempt.join(scene)
        return enter(.switchDatabase(attempt)) ? attempt : nil
    }

    // Every window reads no session while a PostgreSQL switch runs; a switch asked then runs after it.
    var isSwitchingDatabase: Bool {
        guard case .reconnecting(let attempt, _) = state else { return false }
        return attempt.purpose == .switchDatabase
    }

    // A dial, a session check or another window's switch in flight lands first: the teardown would cancel the dial,
    // and the check's lost-transaction notice or the other switch would never land. The newest switch then wins.
    // `open` is the open this switch is a step of: it is the one attempt the switch never waits for.
    private func reconnectWithDatabase(
        _ database: String,
        from scene: ConnectionCoordinator,
        inside open: ConnectionAttempt?
    ) async {
        while true {
            await appState.sessionRedialer.settled(connectionId)
            guard let running = state.attempt, running !== open, let task = running.task else { break }
            _ = await task.value
            if state.attempt === running { break }
        }
        // A window closed during that wait must not tear down the session the other windows now use.
        guard scene.isAttached, activeDatabase != database,
              let switching = beginDatabaseSwitch(from: scene, inside: open) else { return }
        guard switching.purpose == .switchDatabase else {
            await runDatabaseSwitch(to: database, as: switching, from: scene)
            return
        }
        let task = Task {
            await runDatabaseSwitch(to: database, as: switching, from: scene)
            return false
        }
        switching.task = task
        _ = await task.value
    }

    private func runDatabaseSwitch(
        to database: String,
        as switching: ConnectionAttempt,
        from scene: ConnectionCoordinator
    ) async {
        let request = beginPlacementRequest()
        let previous = dialTarget
        await appState.connectionManager.disconnect(connectionId)

        var newConnection = record
        newConnection.database = database

        do {
            let newSession = try await appState.sessionRedialer.redial(
                newConnection,
                schema: nil,
                prompter: scene.prompts,
                joining: false,
                consumer: self,
                stillWanted: { [weak self] in self?.isCurrent(switching) == true }
            ).session
            guard isCurrent(switching) else { return }
            let load = await loadTables(in: nil, on: newSession)
            if let refusal = load.failure { throw refusal }
            guard isCurrent(switching) else { return }
            enter(.adopt(newSession, by: switching))
            commit(load, at: Placement(database: database, schema: activeSchema), onFailure: .keep, for: request)
            UserDefaults.standard.set(database, forKey: ConnectionDefaultsKey.lastDB.name(for: connectionId))
            await loadSchemas(restoring: activeSchema, from: scene)
        } catch {
            guard isCurrent(switching) else { return }
            Self.logger.error("Failed to switch to database \(database, privacy: .private(mask: .hash)): \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            // Back to the database the picker still shows, not the saved one, so the picker stays true.
            do {
                let fallback = try await appState.sessionRedialer.redial(
                    previous,
                    schema: supportsSchemas ? activeSchema : nil,
                    prompter: scene.prompts,
                    joining: false,
                    consumer: self,
                    stillWanted: { [weak self] in self?.isCurrent(switching) == true }
                )
                guard isCurrent(switching),
                      await takeSession(fallback.session, dialedHere: fallback.dialedHere, by: switching) else { return }
                scene.presentFailure(
                    title: ConnectionCoordinator.switchDatabaseFailedTitle,
                    message: classify(error, operation: "switchDatabase").message
                )
            } catch {
                guard isCurrent(switching) else { return }
                enter(.lose(classify(error, operation: "switchDatabase"), switching))
            }
        }
    }

    func switchSchema(to name: String, on session: ConnectionSession) async -> ConnectionFailure? {
        guard !appState.sessionTransactions.isHeldByImport(connectionId) else {
            return ConnectionFailure(error: SessionHeldByImport(), title: ConnectionCoordinator.switchSchemaFailedTitle, redialRepeats: false)
        }
        let request = beginPlacementRequest()
        do {
            try await session.driver.switchSchema(to: name)
        } catch {
            return ConnectionFailure(error: error, title: ConnectionCoordinator.switchSchemaFailedTitle, redialRepeats: false)
        }
        UserDefaults.standard.set(name, forKey: ConnectionDefaultsKey.lastSchema.name(for: connectionId))
        appState.bumpSessionRevision(connectionId)
        let load = await loadTables(in: name, on: session)
        // The session is on the new schema either way, so a refused list empties until a reload can read it.
        commit(load, at: Placement(database: activeDatabase, schema: name), onFailure: .empty, for: request)
        guard let refusal = load.failure else { return nil }
        return ConnectionFailure(error: refusal, title: ConnectionCoordinator.refreshTablesFailedTitle, redialRepeats: true)
    }

    // MARK: - Tables

    func refreshTables() async -> ConnectionFailure? {
        guard let session else { return nil }
        let load = await loadTables(in: supportsSchemas ? activeSchema : nil, on: session)
        commit(load, onFailure: .keep)
        guard let refusal = load.failure else { return nil }
        Self.logger.warning("Failed to refresh tables: \(LogRedaction.publicDescription(of: refusal), privacy: .public) \(refusal.localizedDescription, privacy: .private)")
        return ConnectionFailure(error: refusal, title: ConnectionCoordinator.refreshTablesFailedTitle, redialRepeats: true)
    }

    func refreshTransaction() async {
        await appState.sessionTransactions.refresh(connectionId)
    }

    // A Roll Back from any window can undo DDL; every window asks, and one reload serves them all.
    func reloadAfterRollBack(from scene: ConnectionCoordinator) async {
        guard !isReloadingAfterRollBack else {
            rollBackReloadRequested = true
            return
        }
        isReloadingAfterRollBack = true
        defer { isReloadingAfterRollBack = false }
        repeat {
            rollBackReloadRequested = false
            await reloadAfterRollBackOnce(from: scene)
        } while rollBackReloadRequested
    }

    // A failed read keeps the list it has.
    private func reloadAfterRollBackOnce(from scene: ConnectionCoordinator) async {
        guard !catalog.tablesRefused else {
            await reloadMetadataIfReleased(from: scene)
            return
        }
        // PostgreSQL undoes a `SET search_path` the transaction made, the picker's own among them, so the lists follow
        // the session back.
        if supportsSchemas, let reporting = session?.driver as? any SessionSchemaReporting {
            await reporting.settleCurrentSchema()
            if reporting === session?.driver, reporting.currentSchema.map({ $0 != activeSchema }) == true {
                await follow(from: scene)
            }
        }
        guard let session else { return }
        let load = await loadTables(in: supportsSchemas ? activeSchema : nil, on: session)
        commit(load, onFailure: .keep)
        if let refusal = load.failure {
            Self.logger.warning("Failed to reload tables after a Roll Back: \(LogRedaction.publicDescription(of: refusal), privacy: .public) \(refusal.localizedDescription, privacy: .private)")
        }
        // With autocommit off, a MySQL read opens a transaction.
        await refreshTransaction()
    }

    func reloadMetadataIfReleased(from scene: ConnectionCoordinator) async {
        guard catalog.tablesRefused, let session,
              appState.sessionTransactions.hold(for: connectionId, on: session.driver) == nil else { return }
        let load = await loadTables(in: nil, on: session)
        if let refusal = load.failure {
            Self.logger.warning("Tables are still refused: \(LogRedaction.publicDescription(of: refusal), privacy: .public) \(refusal.localizedDescription, privacy: .private)")
            return
        }
        guard commit(load, onFailure: .keep, clearingRefusal: true) else { return }
        await loadDatabases(restoring: activeDatabase, from: scene)
        await loadSchemas(restoring: activeSchema, from: scene)
    }

    private enum OnFailure {
        case keep
        // The list stays, and reloads in full once nothing holds the session.
        case refuse
        case empty
    }

    private struct CatalogLoad {
        let driver: ObjectIdentifier
        let from: Placement
        let epoch: Int
        var tables: Result<[TableInfo], any Error>?
        var schemas: [String]?
        var databases: [String]?

        var failure: (any Error)? {
            guard case .failure(let error)? = tables else { return nil }
            return error
        }
    }

    private func loadTables(in schema: String?, on session: ConnectionSession) async -> CatalogLoad {
        let from = catalog.placement
        let epoch = placementEpoch
        let driver = ObjectIdentifier(session.driver)
        do {
            let tables = try await session.driver.fetchTables(schema: schema)
            return CatalogLoad(driver: driver, from: from, epoch: epoch, tables: .success(tables))
        } catch {
            return CatalogLoad(driver: driver, from: from, epoch: epoch, tables: .failure(error))
        }
    }

    // The one place a read lands. Placement and lists change in one step, and only on the session the read used: a
    // placement request only while it is the newest, any other read only while nothing moved since it started.
    @discardableResult
    private func commit(
        _ load: CatalogLoad,
        at placement: Placement? = nil,
        onFailure: OnFailure,
        clearingRefusal: Bool = false,
        for request: Int? = nil
    ) -> Bool {
        guard let session, ObjectIdentifier(session.driver) == load.driver else { return false }
        if let request {
            guard request == placementEpoch else { return false }
        } else {
            guard load.epoch == placementEpoch, catalog.placement == load.from else { return false }
        }
        var next = catalog
        next.placement = placement ?? catalog.placement
        switch load.tables {
        case .success(let tables)?:
            next.tables = tables
            next.tablesUnread = false
            if clearingRefusal { next.tablesRefused = false }
        case .failure?:
            switch onFailure {
            case .keep:
                break
            case .refuse:
                next.tablesRefused = true
                next.tablesUnread = next.tables.isEmpty
            case .empty:
                next.tables = []
                next.tablesRefused = true
                next.tablesUnread = true
            }
        case nil:
            break
        }
        if let schemas = load.schemas { next.schemas = schemas }
        if let databases = load.databases { next.databases = databases }
        if next != catalog { catalog = next }
        return true
    }

    // MARK: - Catalog Changes

    // `reloadedHere`: the caller already read the session, the one place a transaction's own DDL shows.
    func noteCatalogChanged(_ kinds: SQLCatalogObjectKinds, reloadedHere: Bool) {
        let board = appState.catalogChanges
        let caughtUp = board.generation(for: connectionId) == seenCatalogGeneration
        board.post(kinds, for: connectionId)
        if reloadedHere, caughtUp {
            seenCatalogGeneration = board.generation(for: connectionId)
        }
    }

    // A statement a window ran may have created or dropped what the lists show; failed reads keep the lists.
    // One reload per connection: a later post waits for it, so an older answer never lands over a newer one.
    func reloadChangedCatalog() async {
        guard !isReloadingCatalog else {
            catalogReloadRequested = true
            return
        }
        isReloadingCatalog = true
        defer { isReloadingCatalog = false }
        repeat {
            catalogReloadRequested = false
            await reloadChangedCatalogOnce()
        } while catalogReloadRequested
    }

    private func reloadChangedCatalogOnce() async {
        let board = appState.catalogChanges
        let generation = board.generation(for: connectionId)
        guard generation != seenCatalogGeneration else { return }
        // A placement in motion would make this read the wrong one's, and a PostgreSQL switch leaves no session to
        // read; the switch's end runs it again.
        guard switchesInFlight == 0, !isSwitchingDatabase else {
            catalogReloadHeldBack = true
            return
        }
        guard let session else { return }
        var wanted = board.kinds(for: connectionId, since: seenCatalogGeneration)
        if !supportsSchemas { wanted.remove(.schemas) }
        if !supportsDatabaseSwitching { wanted.remove(.databases) }
        let kinds = wanted
        let database = supportsDatabaseSwitching ? activeDatabase : ""
        let schema = supportsSchemas ? activeSchema : nil
        let readFrom = catalog.placement
        let epoch = placementEpoch
        let monitor = appState.sessionTransactions
        let matchesSession = catalogMatchesSession(on: session.driver)

        var snapshot: CatalogSnapshot?
        // On the session a read would replace ROW_COUNT() and the warnings, so it is only where the DDL is visible, or
        // where a USE or a role moved the session off what the catalog connection sees, as Refresh reads it there too.
        if matchesSession {
            do {
                snapshot = try await appState.connectionManager.readCatalog(for: connectionId, database: database) {
                    try await Self.readCatalog(kinds, schema: schema, from: $0)
                }
            } catch {
                Self.logger.warning("Reloading the catalog after a change failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
                seenCatalogGeneration = generation
                return
            }
        }
        if snapshot == nil {
            // A server that has a catalog connection but could not open one keeps its lists: a read on the session would
            // replace what the user's last statement left there. Only its own uncommitted DDL sends the read there.
            if matchesSession, appState.connectionManager.opensCatalogConnections(for: connectionId) {
                seenCatalogGeneration = generation
                return
            }
            // A stream on the session would end under this read, so it waits for the session to go idle.
            guard !monitor.isBusy(connectionId) else { return }
            board.beginSessionRead(for: connectionId)
            snapshot = try? await monitor.track(connectionId, reading: true) {
                try await Self.readCatalog(kinds, schema: schema, from: session.driver)
            }
            board.endSessionRead(for: connectionId)
        }
        seenCatalogGeneration = generation
        guard let snapshot else { return }
        var load = CatalogLoad(driver: ObjectIdentifier(session.driver), from: readFrom, epoch: epoch)
        if let tables = snapshot.tables { load.tables = .success(tables) }
        load.schemas = snapshot.schemas
        load.databases = snapshot.databases
        commit(load, onFailure: .keep)
    }

    private struct CatalogSnapshot: Sendable {
        var tables: [TableInfo]?
        var schemas: [String]?
        var databases: [String]?
    }

    // The table list is the read that matters: its failure fails the reload, so a dead connection is dropped.
    nonisolated private static func readCatalog(
        _ kinds: SQLCatalogObjectKinds,
        schema: String?,
        from driver: any DatabaseDriver
    ) async throws -> CatalogSnapshot {
        var snapshot = CatalogSnapshot()
        if kinds.contains(.tables) {
            snapshot.tables = try await driver.fetchTables(schema: schema)
        }
        if kinds.contains(.schemas) {
            snapshot.schemas = try? await driver.fetchSchemas()
        }
        if kinds.contains(.databases) {
            snapshot.databases = try? await driver.fetchDatabases()
        }
        return snapshot
    }

    private static let transactionalDDLTypes: Set<DatabaseType> = [.postgresql, .redshift, .mssql]

    // PostgreSQL, Redshift and SQL Server keep DDL inside the transaction that ran it, where only the session sees it;
    // a session that cannot say whether it holds one counts as holding one.
    func catalogSeesSessionDDL(on driver: (any DatabaseDriver)?) -> Bool {
        guard Self.transactionalDDLTypes.contains(record.type) else { return true }
        return appState.sessionTransactions.isKnownIdle(connectionId, on: driver)
    }

    // Completion reads beside the session only while both see the same tables: same DDL, same database, no table
    // only a procedure on the session made.
    func catalogMatchesSession(on driver: (any DatabaseDriver)?) -> Bool {
        guard catalogSeesSessionDDL(on: driver) else { return false }
        return !appState.catalogChanges.sessionLeftCatalog(
            for: connectionId, driver: driver.map { ObjectIdentifier($0) }
        )
    }

    // MARK: - Lists

    // `wanted` is where the connection was; the session may have opened elsewhere, and the asking window switches back,
    // as a step of `open` when an open asks.
    @discardableResult
    private func loadDatabases(
        restoring wanted: String,
        from scene: ConnectionCoordinator?,
        inside open: ConnectionAttempt? = nil
    ) async -> [String]? {
        guard let session, supportsDatabaseSwitching else { return nil }
        do {
            let listed = try await session.driver.fetchDatabases()
            catalog.databases = listed
            let sessionDB = appState.connectionManager.session(for: connectionId)?.activeDatabase ?? record.database
            if !wanted.isEmpty, listed.contains(wanted) {
                catalog.placement.database = sessionDB
                if wanted != sessionDB {
                    await scene?.switchDatabase(to: wanted, inside: open)
                }
            } else {
                catalog.placement.database = sessionDB
                // A database the connection names by its id is listed by its name, which the driver reports.
                if !listed.contains(activeDatabase), let reported = session.driver.currentDatabase,
                   listed.contains(reported) {
                    await scene?.switchDatabase(to: reported, inside: open)
                }
            }
            return listed
        } catch {
            Self.logger.warning("Failed to load databases: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            return nil
        }
    }

    // `known` is a list the dial already read on this session.
    private func loadSchemas(restoring wanted: String, from scene: ConnectionCoordinator?, listed known: [String]? = nil) async {
        guard let session, supportsSchemas else { return }
        do {
            let listed: [String]
            if let known {
                listed = known
            } else {
                listed = try await session.driver.fetchSchemas()
            }
            catalog.schemas = listed
            let currentSchema = session.driver.currentSchema ?? "public"
            if listed.contains(wanted), wanted != currentSchema {
                catalog.placement.schema = currentSchema
                // A switch in flight lands its own schema, which the restore never moves back.
                if switchesInFlight == 0 {
                    await restoreSchema(wanted, on: session, reportingTo: scene)
                }
            } else if !listed.contains(activeSchema) {
                catalog.placement.schema = currentSchema
            }
        } catch {
            Self.logger.warning("Failed to load schemas: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    // On the model's own session, as a switch every window waits for: a window that asked may be pinned on another
    // session. Its failure is that window's to hear only while it shows the live session.
    private func restoreSchema(_ name: String, on session: ConnectionSession, reportingTo scene: ConnectionCoordinator?) async {
        beginSwitch()
        let failure = await switchSchema(to: name, on: session)
        endSwitch()
        if let failure, let scene, scene.showsLiveSession {
            await scene.report(failure, operation: "switchSchema")
        }
        // What the restore held back goes now, as it does after a window's own switch.
        if let lead = scene ?? followRequester {
            await runHeldBackWork(from: lead)
        } else if catalogReloadHeldBack, switchesInFlight == 0 {
            catalogReloadHeldBack = false
            await reloadChangedCatalog()
        }
    }
}
