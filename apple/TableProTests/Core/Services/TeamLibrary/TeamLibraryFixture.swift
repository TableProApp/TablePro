//
//  TeamLibraryFixture.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport

// The core's Team Library as one sign-in's sync service holds it. Once the sign-in it was opened with ends, it refuses
// what reads or sends that sign-in's data, and still lists, discards, reports and deletes. A call that names another
// owner than the engine's is refused, as the core refuses it.
final class FakeTeamLibraryEngine: FakeTeamConflictEngine, TeamLibraryEngine, @unchecked Sendable {
    private let state = NSLock()
    private let owner: TeamLibraryOwnerArg
    private var teams: [TeamLibraryTeamInfo]
    private var statuses: [TeamScopeStatusInfo] = []
    private var scopes: [String] = []
    private var unsentEdits: [UnsentTeamEditInfo] = []
    private var publishAnswer: Result<TeamPublishInfo, CoreError> = .success(TeamPublishInfo(edits: 1, conflicts: 0, unsent: 0, problem: nil))
    private var syncAnswer: CoreError?
    private var deleteFailure: CoreError?
    private var importFailure: CoreError?
    private var unsentFailure: CoreError?
    private var teamsFailure: CoreError?
    private var vaultKeys: [String: VaultKeyInfo] = [:]
    private var ended = false
    private var teamReadGate: AsyncGate?
    private var teamReadCount = 0
    private var passGate: AsyncGate?
    private var connectionEditGate: AsyncGate?
    private(set) var connectionPublishes: [(team: String, connections: [LibraryConnectionRecord])] = []
    private(set) var connectionEdits: [(team: String, connection: LibraryConnectionRecord, changes: [TeamSecretChangeArg])] = []
    private var heldSecrets: [String: [TeamSecretArg]] = [:]
    private var secretsFailure: CoreError?
    private(set) var queryPublishes: [(team: String, folders: [TeamFolderArg], queries: [TeamQueryArg])] = []
    private(set) var removals: [(team: String, items: [TeamLibraryItemRef])] = []
    private(set) var discards: [String?] = []
    private(set) var deletes = 0
    private(set) var imports: [[TeamLibraryImportArg]] = []
    private(set) var passes = 0
    private(set) var namedOwners: [TeamLibraryOwnerArg] = []
    let moveBook = FakeQueryMoves()
    // What `FakeTeamEncryption.swift` answers with.
    let encryption = FakeTeamEncryption()
    // What `FakeLiveEditing.swift` answers with.
    let live = FakeLiveEditing()
    // What `FakeItemHistory.swift` answers with.
    let versionBook = FakeItemHistory()

    init(teams: [TeamLibraryTeamInfo] = [TeamLibraryFixture.acme()], owner: TeamLibraryOwnerArg = TeamLibraryFixture.owner) {
        self.teams = teams
        self.owner = owner
        super.init()
    }

    func hold(teams: [TeamLibraryTeamInfo]? = nil, statuses: [TeamScopeStatusInfo]? = nil, unsent: [UnsentTeamEditInfo]? = nil) {
        state.withLock {
            if let teams { self.teams = teams }
            if let statuses { self.statuses = statuses }
            if let unsent { unsentEdits = unsent }
        }
    }

    // What the server's last answer named, a team by its id; empty until it answered.
    func hold(scopes: [String]) {
        state.withLock { self.scopes = scopes }
    }

    func scopeStatuses() -> [ScopeStatusInfo] {
        state.withLock { scopes }.map {
            ScopeStatusInfo(scope: $0, writable: true, personalSync: nil, passwordSync: nil, historySync: nil)
        }
    }

    func hold(vaultKeys: [String: VaultKeyInfo]) {
        state.withLock { self.vaultKeys = vaultKeys }
    }

    func vaultKey(vault: String) async throws -> VaultKeyInfo? {
        try signedIn()
        return state.withLock { vaultKeys[vault] }
    }

    // What the team's envelopes open to for one connection id, as the core answers it.
    func hold(secrets: [TeamSecretArg], for connectionId: String) {
        state.withLock { heldSecrets[connectionId] = secrets }
    }

    func failSecretReads(with error: CoreError?) {
        state.withLock { secretsFailure = error }
    }

    func answerPublishes(with answer: Result<TeamPublishInfo, CoreError>) {
        state.withLock { publishAnswer = answer }
    }

    func answerPasses(with error: CoreError?) {
        state.withLock { syncAnswer = error }
    }

    func failDeletes(with error: CoreError?) {
        state.withLock { deleteFailure = error }
    }

    func failImports(with error: CoreError?) {
        state.withLock { importFailure = error }
    }

    func failUnsentReads(with error: CoreError?) {
        state.withLock { unsentFailure = error }
    }

    func failTeamReads(with error: CoreError?) {
        state.withLock { teamsFailure = error }
    }

    // The next pass waits at the gate before it answers.
    func holdNextPass(at gate: AsyncGate) {
        state.withLock { passGate = gate }
    }

    // The sign-in the service was opened with ended.
    func endSignIn() {
        state.withLock { ended = true }
    }

    var teamReads: Int { state.withLock { teamReadCount } }

    // The next read of the teams waits at the gate after it took what it answers.
    func holdNextTeamRead(at gate: AsyncGate) {
        state.withLock { teamReadGate = gate }
    }

    // The next edit of a team's copy waits at the gate before it answers.
    func holdNextConnectionEdit(at gate: AsyncGate) {
        state.withLock { connectionEditGate = gate }
    }

    func signedIn() throws {
        if state.withLock({ ended }) {
            throw TeamConflictFixture.failure("sync.team_library.signed_in_changed")
        }
    }

    func check(_ expected: TeamLibraryOwnerArg) throws {
        state.withLock { namedOwners.append(expected) }
        guard expected == owner else { throw TeamConflictFixture.failure("sync.team_library.other_owner") }
    }

    func teamLibraryOwner() -> TeamLibraryOwnerArg? {
        owner
    }

    func teamLibrary(expectedOwner: TeamLibraryOwnerArg) async throws -> [TeamLibraryTeamInfo] {
        try check(expectedOwner)
        try signedIn()
        let (answer, gate) = try state.withLock { () throws -> ([TeamLibraryTeamInfo], AsyncGate?) in
            if let teamsFailure { throw teamsFailure }
            teamReadCount += 1
            let gate = teamReadGate
            teamReadGate = nil
            return (teams, gate)
        }
        await gate?.wait()
        return answer
    }

    func publishTeamConnections(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        connections: [LibraryConnectionRecord]
    ) async throws -> TeamPublishInfo {
        try check(expectedOwner)
        try signedIn()
        return try state.withLock {
            connectionPublishes.append((teamId, connections))
            return try publishAnswer.get()
        }
    }

    func publishTeamConnectionEdit(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        connection: LibraryConnectionRecord,
        changes: [TeamSecretChangeArg]
    ) async throws -> TeamPublishInfo {
        try check(expectedOwner)
        try signedIn()
        let gate = state.withLock { () -> AsyncGate? in
            defer { connectionEditGate = nil }
            return connectionEditGate
        }
        await gate?.wait()
        return try state.withLock {
            connectionEdits.append((teamId, connection, changes))
            return try publishAnswer.get()
        }
    }

    func teamConnectionSecrets(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        connectionId: String
    ) async throws -> [TeamSecretArg] {
        try check(expectedOwner)
        try signedIn()
        return try state.withLock {
            if let secretsFailure { throw secretsFailure }
            return heldSecrets[connectionId] ?? []
        }
    }

    func publishTeamSavedQueries(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        folders: [TeamFolderArg],
        queries: [TeamQueryArg]
    ) async throws -> TeamPublishInfo {
        try check(expectedOwner)
        try signedIn()
        return try state.withLock {
            queryPublishes.append((teamId, folders, queries))
            return try publishAnswer.get()
        }
    }

    func removeTeamItems(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        items: [TeamLibraryItemRef]
    ) async throws -> TeamPublishInfo {
        try check(expectedOwner)
        try signedIn()
        return try state.withLock {
            removals.append((teamId, items))
            let answer = try publishAnswer.get()
            if answer.edits > 0 {
                teams = teams.map { team in
                    guard team.teamId == teamId else { return team }
                    var left = team
                    left.items.removeAll { held in
                        items.contains { $0.kind == held.kind && $0.id == held.id.lowercased() }
                    }
                    return left
                }
            }
            return answer
        }
    }

    func unsentTeamEdits(expectedOwner: TeamLibraryOwnerArg) async throws -> [UnsentTeamEditInfo] {
        try check(expectedOwner)
        return try state.withLock {
            if let unsentFailure { throw unsentFailure }
            return unsentEdits
        }
    }

    func discardTeamEdits(expectedOwner: TeamLibraryOwnerArg, teamId: String?) async throws {
        try check(expectedOwner)
        state.withLock {
            discards.append(teamId)
            unsentEdits.removeAll { teamId == nil || $0.teamId == teamId }
        }
    }

    func deleteTeamLibraryData(expectedOwner: TeamLibraryOwnerArg) async throws {
        try check(expectedOwner)
        try state.withLock {
            if let deleteFailure { throw deleteFailure }
            deletes += 1
            unsentEdits = []
            teams = []
        }
    }

    func teamScopeStatus(expectedOwner: TeamLibraryOwnerArg) async throws -> [TeamScopeStatusInfo] {
        try check(expectedOwner)
        return state.withLock { statuses }
    }

    func importTeamLibrary(expectedOwner: TeamLibraryOwnerArg, teams: [TeamLibraryImportArg]) async throws {
        try check(expectedOwner)
        try signedIn()
        try state.withLock {
            if let importFailure { throw importFailure }
            imports.append(teams)
        }
    }

    // A pass the team took everything in, unless told otherwise.
    func syncNow(why: PassReasonTag) async throws {
        let gate = state.withLock { () -> AsyncGate? in
            let gate = passGate
            passGate = nil
            return gate
        }
        await gate?.wait()
        try state.withLock {
            passes += 1
            if let syncAnswer { throw syncAnswer }
            unsentEdits.removeAll { edit in
                if case .refused = edit.state { return false }
                return true
            }
        }
    }
}

@MainActor
final class FakeTeamLibrarySource: TeamLibraryEngineSource {
    var current: FakeTeamLibraryEngine
    let signals = PassthroughSubject<Void, Never>()
    private(set) var keptOwners: [TeamLibraryOwnerArg?] = []
    var deleteOthersFailure: CoreError?
    // The next delete of other owners' data waits at the gate.
    var deleteOthersGate: AsyncGate?

    init(_ engine: FakeTeamLibraryEngine) {
        current = engine
    }

    var changes: AnyPublisher<Void, Never> {
        signals.eraseToAnyPublisher()
    }

    func engine() async throws -> any TeamLibraryEngine {
        current
    }

    func deleteOtherOwners(keep: TeamLibraryOwnerArg?) async throws {
        keptOwners.append(keep)
        if let gate = deleteOthersGate {
            deleteOthersGate = nil
            await gate.wait()
        }
        if let deleteOthersFailure { throw deleteOthersFailure }
    }
}

// A signed-in account with the team_library feature over a fake engine, with earlier builds' folders in a temporary one.
@MainActor
final class TeamLibraryFixture {
    nonisolated static let team = "team_01jbvh7pn9e3sv4bzq4rqk4kzh"
    nonisolated static let owner = TeamLibraryOwnerArg(apiOrigin: AccountServer.production.apiOrigin.absoluteString, accountId: "acct_test")

    let account: AccountFixture
    let engine: FakeTeamLibraryEngine
    let source: FakeTeamLibrarySource
    let defaults: EphemeralDefaults
    let directory: URL
    let legacy: TeamLibraryLegacyImport
    private(set) var discarded: [[String]] = []
    private(set) var forgottenRows: [UUID] = []
    private(set) var purgedRows: Set<UUID> = []
    private(set) var stepUps: [StepUpChallenge] = []
    var stepUpFailure: AccountError?
    private(set) var library: TeamLibrary!
    private(set) var savedQueryPushes = 0

    init(
        engine: FakeTeamLibraryEngine = FakeTeamLibraryEngine(),
        signedIn: Bool = true,
        now: @escaping @Sendable () -> Date = { Date() }
    ) async throws {
        account = try AccountFixture(now: now)
        await account.server.set { $0.features = ["team_library"] }
        if signedIn {
            try await account.signIn()
        }
        self.engine = engine
        source = FakeTeamLibrarySource(engine)
        defaults = try EphemeralDefaults()
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("TeamLibraryTests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        legacy = TeamLibraryLegacyImport(
            flatDirectory: directory.appendingPathComponent("TeamLibrary", isDirectory: true),
            legacyFile: directory.appendingPathComponent("team_library.json"),
            cacheRoot: directory.appendingPathComponent("TeamLibraryCache", isDirectory: true),
            defaults: defaults.defaults
        )
        library = makeLibrary()
    }

    deinit {
        try? FileManager.default.removeItem(at: directory)
    }

    // A new launch over the same engine and folders.
    func relaunch() {
        library = makeLibrary()
    }

    private func makeLibrary() -> TeamLibrary {
        TeamLibrary(
            source: source,
            account: account.services,
            legacy: legacy,
            reportDiscarded: { [weak self] in self?.discarded.append($0) },
            forgetRowSecrets: { [weak self] in self?.forgottenRows += $0 },
            openedRows: TeamConnectionLedger(defaults: defaults.defaults) { [weak self] in self?.purgedRows.formUnion($0) },
            pushSavedQueries: { [weak self] in
                self?.savedQueryPushes += 1
                return true
            },
            stepUp: StepUpRetry { [weak self] challenge in
                self?.stepUps.append(challenge)
                if let failure = self?.stepUpFailure { throw failure }
            }
        )
    }

    // Started; signed in, until it shows the engine's teams this account writes.
    func start() async throws {
        library.start()
        guard account.access.state.isSignedIn else { return }
        try await waitUntil { !self.library.writableTeams.isEmpty }
    }

    func refuseRefresh() async throws {
        await account.server.set { $0.refusesRefresh = true }
        await account.services.refreshEntitlement()
        try await waitUntil { !self.account.access.state.isSignedIn }
        await account.server.set { $0.refusesRefresh = false }
    }

    // MARK: - Records

    nonisolated static func acme(role: TeamRoleTag? = .owner, canWrite: Bool = true, items: [TeamLibraryItemInfo] = []) -> TeamLibraryTeamInfo {
        TeamLibraryTeamInfo(teamId: team, name: "Acme", role: role, canWrite: canWrite, items: items)
    }

    nonisolated static func item(
        _ kind: TeamLibraryKindTag,
        _ id: String,
        _ fields: [String: Any],
        updatedBy: String? = nil
    ) -> TeamLibraryItemInfo {
        TeamLibraryItemInfo(kind: kind, id: id, fieldsJson: json(fields), connection: nil, updatedBy: updatedBy, updatedAtMs: nil)
    }

    // A connection item as the core reads it; `readable` false is one it read as none, such as a copy whose SSH host
    // ssh would refuse.
    nonisolated static func connection(
        _ id: String,
        name: String,
        additionalFields: [String: String] = [:],
        readable: Bool = true,
        updatedBy: String? = nil,
        updatedAtMs: Int64? = nil
    ) -> TeamLibraryItemInfo {
        var connection = DatabaseConnection(
            name: name, host: "db.internal", port: 5_432, database: "app", username: "app", type: .postgresql
        )
        connection.additionalFields = additionalFields
        let fields: [String: Any] = ["name": name, "host": "db.internal", "port": 5_432, "database": "app", "username": "app", "type": "PostgreSQL"]
        return TeamLibraryItemInfo(
            kind: .connection,
            id: id,
            fieldsJson: json(fields),
            connection: readable ? LibraryRecordMapping.record(connection, keeping: nil) : nil,
            updatedBy: updatedBy,
            updatedAtMs: updatedAtMs
        )
    }

    nonisolated static func unsent(_ name: String, state: UnsentTeamEditTag = .pending) -> UnsentTeamEditInfo {
        UnsentTeamEditInfo(
            teamId: team,
            item: TeamLibraryItemRef(kind: .query, id: name.lowercased()),
            name: name,
            deletion: false,
            state: state
        )
    }

    nonisolated static func json(_ object: [String: Any]) -> String {
        let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data("{}".utf8)
        return String(decoding: data, as: UTF8.self)
    }

    nonisolated static func object(_ json: String?) -> [String: Any]? {
        json.flatMap { (try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any] }
    }

    nonisolated static func favorite(name: String, folderID: UUID? = nil) -> SQLFavorite {
        SQLFavorite(
            id: UUID(), name: name, query: "SELECT 1", keyword: nil, folderId: folderID, connectionId: nil,
            sortOrder: 0, createdAt: Date(), updatedAt: Date()
        )
    }
}
