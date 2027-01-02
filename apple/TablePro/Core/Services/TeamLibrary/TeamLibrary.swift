//
//  TeamLibrary.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI

internal enum TeamLibraryPublishResult: Equatable, Sendable {
    case unchanged
    case published(Int)
    // The team took the connections, and their passwords stayed on this Mac.
    case publishedWithoutPasswords(Int, TeamPasswordsLeftOut)
    case conflicts(Int)
    // Kept on this Mac and pushed once the team library answers again.
    case queued(TeamLibraryFailure)
}

// Why a publish carried no team envelope, as the core names it.
internal enum TeamPasswordsLeftOut: Equatable, Sendable {
    // The team's policy turns password sync off.
    case off
    // An owner or admin has not confirmed this account's keys for the team yet.
    case notConfirmed
    // The team key is being replaced after a member or device left.
    case rotationDue
    // The role this account holds writes no team secret.
    case role
    // This Mac signed in with a license key, which holds no keys and writes no team secret.
    case licenseKeySignIn

    init?(code: String?) {
        switch code {
        case "sync.team_library.passwords_off": self = .off
        case "sync.team_library.not_confirmed": self = .notConfirmed
        case "sync.team_library.rotation_due": self = .rotationDue
        case "sync.team_library.passwords_role": self = .role
        case "sync.team_library.interactive_sign_in_required": self = .licenseKeySignIn
        default: return nil
        }
    }
}

internal enum TeamLibraryPublishError: Error, Equatable {
    case notWritable
    // The person closed the confirmation that creating the team's keys asked for.
    case canceled
    case failed(TeamLibraryFailure)
}

// A team as the person picked it, in the sign-in shown then: the publish goes out only if that sign-in is still the one.
internal struct TeamLibraryDestination: Sendable {
    let teamID: String
    fileprivate let sessionID: String?
    fileprivate let owner: TeamLibraryOwnerArg?
}

// Team Library on the core engine (core ADR 0054): the engine pulls each team this account reads, keeps this Mac's
// edits on disk until the team takes them, and holds what both sides changed for Keep Mine or Keep Theirs. This shows
// what it holds for the sign-in in front of the app and publishes through it, under M1's rules:
// - Sign Out and a switch of server or account list the unsent edits and ask Upload, Discard or Cancel, and the
//   account's Team Library data is deleted, verified, once it has signed out (`signOut(through:)`).
// - An involuntary sign-out keeps the data with its owner (server and account) for that owner's next sign-in. A sign-in
//   by another owner deletes it and names the edits that went.
// - Once the server said team_library is gone, as when the plan ended, what this Mac holds shows and takes no change.
//   Too long without an answer it shows nothing, whatever the last one said: who was removed from the team and stays
//   offline keeps no library.
// - Nothing of a sign-in shows once it ends, and a publish is bound to the sign-in shown when its team was picked.
// - Quitting asks nothing: the edits wait on disk.
@MainActor
internal final class TeamLibrary: ObservableObject {
    static let shared = TeamLibrary(
        source: LiveTeamLibraryEngineSource(host: .shared, core: { try await CoreStoreHost.shared.core() }),
        account: .shared,
        legacy: .live()
    )

    private static let logger = Logger(subsystem: "com.TablePro", category: "TeamLibrary")

    @Published private(set) var content: TeamLibraryContent = .empty
    @Published private(set) var writableTeams: [TeamLibraryTeam] = []
    @Published private(set) var status: TeamLibrarySyncStatus = .idle
    // Edits the team has not taken yet: pending, in conflict, refused or waiting for a first pull.
    @Published private(set) var unsent: [UnsentTeamEditInfo] = []
    // Each team's encryption, by its scope name; a team the core has said nothing about is missing.
    @Published private(set) var encryption: [String: TeamEncryptionStatus] = [:]
    @Published private(set) var waits: [TeamLibraryWait] = []
    // What each vault's server said of its items' earlier versions, by its scope name.
    @Published private(set) var history: [String: ItemHistoryAccessTag] = [:]
    @Published private(set) var moves = QueryMoveList()
    // The vaults the lists show apart. Empty while no team has a second one, so the lists stay as they were.
    @Published private(set) var vaults: [TeamLibraryVault] = []
    // Every scope with the team it is of, one-vault teams included.
    @Published private(set) var vaultScopes: [TeamLibraryScope] = []
    // The writable teams whose plan still takes changes.
    @Published private(set) var editableTeamIDs: Set<String> = []
    // Of those, the ones that take a move now: nothing of theirs waits for a key, an approval or an update.
    @Published private(set) var moveTeams: [TeamLibraryTeam] = []
    // The vaults whose queries this account can edit together with others.
    @Published private(set) var liveVaultIDs: Set<String> = []
    // What was typed with others in a vault this account lost, and never reached them.
    @Published private(set) var keptLiveTexts: [UnsentLiveTextInfo] = []
    private(set) var ownedTeamIDs: Set<String> = []
    // What the account says before any team answers, so a restart offline knows it too.
    private var planTakesChanges = false
    // False from a change of the library until a read of it commits, so nobody takes the text from before for news.
    private(set) var isContentCurrent = false
    private var roles: [String: TeamRoleTag?] = [:]
    private var readFailure: TeamLibraryFailure?
    // Of those, what a vault or a team this account lost can't take anymore.
    @Published private(set) var keptEdits: [TeamLibraryKeptEdits] = []
    // The core still lists what was copied, and a second copy would make the queries twice.
    @Published private(set) var copiedKeptEdits: Set<String> = []
    // Why `unsent` is an older reading, when it is one: nobody knows then whether the team took a save.
    private(set) var unsentFailure: TeamLibraryFailure?
    private var blockedSaveRead: Task<Void, Never>?
    let conflicts: TeamLibraryConflictsModel

    private let source: any TeamLibraryEngineSource
    private let account: AccountServices
    private let legacy: TeamLibraryLegacyImport
    private let reportDiscarded: @MainActor ([String]) -> Void
    private let forgetSecrets: @MainActor () -> Void
    private let forgetRowSecrets: @MainActor ([UUID]) -> Void
    private let openedRows: TeamConnectionLedger
    private let pushSavedQueries: @MainActor () async -> Bool
    private let stepUp: StepUpRetry
    private var teamNames: [String: String] = [:]
    private var lastStatuses: [TeamScopeStatusInfo] = []
    private var observers: Set<AnyCancellable> = []
    // Each read and each change of sign-in takes the next one, so an answer begun under an older one changes nothing.
    private var generation = 0
    private var shownSession: String?
    // The owner whose data is on this Mac, and its edits as last read, named for the notice a later owner's sign-in gives.
    private var owner: TeamLibraryOwnerArg?
    private var ownerUnsent: [String] = []
    private var publishing = 0
    private var moveWaiters: [CheckedContinuation<Void, Never>] = []
    private var hasRestored = false
    // Each change of the sign-in or of the owner takes the next one. The account publishes its state before the host
    // opens the next sign-in's service, so work that sees the same value after an await still holds that sign-in's
    // service.
    private var signIn = 0

    init(
        source: any TeamLibraryEngineSource,
        account: AccountServices,
        legacy: TeamLibraryLegacyImport,
        reportDiscarded: @escaping @MainActor ([String]) -> Void = TeamLibraryUnsentChanges.presentDiscarded,
        forgetSecrets: @escaping @MainActor () -> Void = {
            ConnectionStorage.shared.removeSharedRowSecrets()
            ConnectionEditorSheetController.closeTeamCopyEditors()
        },
        forgetRowSecrets: @escaping @MainActor ([UUID]) -> Void = { rows in
            for row in rows {
                ConnectionStorage.shared.setSharedRowSecrets([:], for: row)
            }
        },
        openedRows: TeamConnectionLedger = TeamConnectionLedger(),
        pushSavedQueries: @escaping @MainActor () async -> Bool = { await SQLFavoriteManager.shared.pushToCore() },
        stepUp: StepUpRetry = .live
    ) {
        self.source = source
        self.account = account
        self.legacy = legacy
        self.reportDiscarded = reportDiscarded
        self.forgetSecrets = forgetSecrets
        self.forgetRowSecrets = forgetRowSecrets
        self.openedRows = openedRows
        self.pushSavedQueries = pushSavedQueries
        self.stepUp = stepUp
        conflicts = TeamLibraryConflictsModel(engine: { try await source.engine() })
    }

    var notUploadedCount: Int {
        unsent.count
    }

    var lostCount: Int {
        unsent.count(where: \.isLost)
    }

    var publishableTeams: [TeamLibraryTeam] {
        writableTeams.filter { editableTeamIDs.contains($0.id) }
    }

    // Nil asks for the one list of a library with no second vault.
    func isViewOnly(_ scopeID: String?) -> Bool {
        let scopes = scopeID.map { id in vaultScopes.filter { $0.id == id } } ?? vaultScopes
        return !scopes.isEmpty && scopes.allSatisfy(\.isPaused)
    }

    func start() {
        guard observers.isEmpty else { return }
        source.changes
            .sink { [weak self] in
                Task { @MainActor [weak self] in await self?.refresh() }
            }
            .store(in: &observers)
        // In order and at once: `state` is the one being published, which `access.state` holds only after this.
        account.access.$state
            .removeDuplicates()
            .sink { [weak self] state in self?.follow(state) }
            .store(in: &observers)
    }

    // Taken when the person picks the team, before any confirmation waits.
    func destination(_ teamID: String) -> TeamLibraryDestination {
        TeamLibraryDestination(teamID: teamID, sessionID: shownSession, owner: owner)
    }

    // False once its sign-in ended or this account no longer has the vault, and stays so.
    func isOpen(_ destination: TeamLibraryDestination) -> Bool {
        destination.sessionID != nil && destination.sessionID == shownSession
            && vaultScopes.contains { $0.id == destination.teamID }
    }

    // Not while it isn't known: the library is read again after a sign-in, and a read can fail.
    func hasLost(_ teamID: String) -> Bool {
        isContentCurrent && !roles.keys.contains(teamID)
    }

    func teamName(of teamID: String) -> String? {
        teamNames[teamID]
    }

    // The engine's own signal: a conversion says through it that it moved.
    var engineChanges: AnyPublisher<Void, Never> {
        source.changes
    }

    // A team encryption call for the sign-in shown, whose answer is dropped once that sign-in ends.
    func withEncryption<Value: Sendable>(
        _ call: (any TeamEncryptionEngine, TeamLibraryOwnerArg) async throws -> Value
    ) async throws -> Value {
        guard let session = shownSession, let owner else { throw TeamLibraryFailure.signedOut }
        let engine = try await source.engine()
        guard session == shownSession else { throw TeamLibraryFailure.signedOut }
        let value = try await call(engine, owner)
        guard session == shownSession else { throw TeamLibraryFailure.signedOut }
        return value
    }

    func liveEngine() async throws -> any LiveEditingEngine {
        try await source.engine()
    }

    func discardLiveText(_ kept: UnsentLiveTextInfo) async throws {
        try await source.engine().discardLiveText(vault: kept.vault, queryId: kept.queryId)
        keptLiveTexts.removeAll { $0 == kept }
    }

    // A call on a vault's versions for the sign-in `vault` was opened in, whose answer is dropped once it ends.
    func readHistory<Value: Sendable>(
        in vault: TeamLibraryDestination,
        _ call: (any TeamLibraryEngine, TeamLibraryOwnerArg) async throws -> Value
    ) async throws -> Value {
        guard let session = vault.sessionID, let owner = vault.owner, session == shownSession else {
            throw TeamLibraryFailure.signedOut
        }
        let engine = try await source.engine()
        guard session == shownSession else { throw TeamLibraryFailure.signedOut }
        let value = try await call(engine, owner)
        guard session == shownSession else { throw TeamLibraryFailure.signedOut }
        return value
    }

    func confirmingAccount<Value>(_ call: () async throws -> Value) async throws -> Value {
        try await stepUp.run(call)
    }

    func discardUnsent(team teamID: String) async throws {
        guard let owner else { throw TeamLibraryFailure.signedOut }
        try await source.engine().discardTeamEdits(expectedOwner: owner, teamId: teamID)
        await refresh()
    }

    func copyKept(_ kept: TeamLibraryKeptEdits) async throws(SavedQueryFailure) {
        guard !copiedKeptEdits.contains(kept.id) else { return }
        guard try await copyToMyQueries(kept.copyable, from: destination(kept.id)) > 0 else {
            throw .code("sync.team_library.item_gone")
        }
        copiedKeptEdits.insert(kept.id)
    }

    // The next pass takes the rest of what this Mac held of it, which the core kept with the edits.
    func discardKept(_ teamID: String) async throws {
        try await discardUnsent(team: teamID)
        copiedKeptEdits.remove(teamID)
        do {
            try await source.engine().syncNow(why: .person)
        } catch {
            Self.logger.notice("The pass after a discard failed: \(error.publicLogShape, privacy: .public)")
        }
        await refresh()
    }

    func unsentCount(in teamID: String) -> Int? {
        unsentFailure == nil ? unsent.count { $0.teamId == teamID } : nil
    }

    // A failed read keeps what shows.
    func refresh() async {
        guard let session = shownSession, let owner else {
            // Personal conflicts need no Team Library, only a sign-in: TablePro Sync chosen again after Off can open
            // some (core ADR 0104).
            if account.access.state.isSignedIn {
                await conflicts.refresh()
            }
            return
        }
        generation += 1
        let started = generation
        do {
            let engine = try await source.engine()
            let teams = try await engine.teamLibrary(expectedOwner: owner)
            // The teams show whatever else fails to read; the status and the edits keep their last reading.
            let statuses = (try? await engine.teamScopeStatus(expectedOwner: owner)) ?? lastStatuses
            let scopes = Set(engine.scopeStatuses().map(\.scope))
            let unsent = await Self.unsentEdits(of: engine, for: owner)
            let moves = (try? await engine.queryMoves(expectedOwner: owner))?.map(QueryMoveEntry.init) ?? self.moves.entries
            var encryption: [String: TeamEncryptionStatus] = [:]
            for team in teams {
                var state = Self.encryption(engine.encryptionStatus(of: team), problem: Self.problem(of: team.teamId, in: statuses))
                if state.access == .keyStopped(.unknown), let stop = try? await engine.keyStop(team: team.teamId) {
                    state.access = .keyStopped(stop)
                }
                encryption[team.teamId] = state == .unknown ? nil : state
            }
            var vaultKeys: [String: VaultKeyInfo] = [:]
            for vault in teams where vault.vaultOf != nil {
                vaultKeys[vault.teamId] = try? await engine.vaultKey(vault: vault.teamId)
            }
            let keptLiveTexts = (try? await engine.unsentLiveTexts())?.filter { $0.blocked != nil } ?? self.keptLiveTexts
            var history: [String: ItemHistoryAccessTag] = [:]
            for team in teams {
                history[team.teamId] = (try? await engine.itemHistoryAccess(vault: team.teamId)) ?? self.history[team.teamId]
            }
            guard started == generation, session == shownSession else { return }
            if history != self.history {
                self.history = history
            }
            let liveVaultIDs = Set(teams.map(\.teamId).filter { (try? engine.canEditTogether(vault: $0)) == true })
            if liveVaultIDs != self.liveVaultIDs { self.liveVaultIDs = liveVaultIDs }
            if keptLiveTexts != self.keptLiveTexts { self.keptLiveTexts = keptLiveTexts }
            commit(
                teams: teams,
                statuses: statuses,
                scopes: scopes,
                unsent: unsent,
                encryption: encryption,
                vaultKeys: vaultKeys,
                moves: moves
            )
            // From the same service: one read while another provider's service opens would wait for the state file
            // this one still holds (E2E F17).
            await conflicts.refresh(from: engine)
        } catch {
            guard started == generation, session == shownSession else { return }
            Self.logger.error("Reading the team library failed: \(error.publicLogShape, privacy: .public)")
            readFailure = TeamLibraryFailure(error)
            // An account that never had the library misses nothing.
            if publishing == 0, planTakesChanges || !vaultScopes.isEmpty {
                status = .failed(TeamLibraryFailure(error))
            }
        }
    }

    private static func unsentEdits(
        of engine: any TeamLibraryEngine,
        for owner: TeamLibraryOwnerArg
    ) async -> Result<[UnsentTeamEditInfo], TeamLibraryFailure> {
        do {
            return .success(try await engine.unsentTeamEdits(expectedOwner: owner))
        } catch {
            logger.error("Reading the unsent Team Library edits failed: \(error.publicLogShape, privacy: .public)")
            return .failure(TeamLibraryFailure(error))
        }
    }

    // MARK: - Team secrets

    // What the team's envelopes hold for the connection, opened for where the team's copy points now. Empty when the
    // team holds none this Mac can open. Nil when the team library could not be read, or when the team's copy no
    // longer points where `connection` does, so a secret never goes to a destination it was not sealed for.
    func secrets(for connection: TeamLibraryConnection) async -> [ConnectionSecretItem: String]? {
        guard let session = shownSession, let owner else { return nil }
        do {
            let engine = try await source.engine()
            let opened = try await engine.teamConnectionSecrets(
                expectedOwner: owner,
                teamId: connection.teamID,
                connectionId: connection.id
            )
            let teams = try await engine.teamLibrary(expectedOwner: owner)
            guard session == shownSession,
                  let held = TeamLibraryContent(teams: teams).connections.first(where: { $0.rowID == connection.rowID }),
                  Self.signsInAlike(held.connection, connection.connection)
            else { return nil }
            var secrets: [ConnectionSecretItem: String] = [:]
            for secret in opened {
                guard let item = ConnectionSecretItem(teamEnvelopeKind: secret.kind) else { continue }
                secrets[item] = secret.value
            }
            return secrets
        } catch {
            Self.logger.error("Reading a team connection's secrets failed: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    nonisolated static func signsInAlike(_ lhs: DatabaseConnection, _ rhs: DatabaseConnection) -> Bool {
        lhs.destination == rhs.destination && lhs.username == rhs.username
            && lhs.tunnelPresetDestination == rhs.tunnelPresetDestination
    }

    // MARK: - Publishing

    // An edit of the team's copy by an owner, admin or editor, under the team's id for it. `secretChanges` names only
    // the secrets the person set, or cleared with an empty value; the team keeps every other.
    func publishConnectionEdit(
        _ edited: DatabaseConnection,
        of original: TeamLibraryConnection,
        secretChanges: [ConnectionSecretItem: String],
        to destination: TeamLibraryDestination
    ) async throws(TeamLibraryPublishError) -> TeamLibraryPublishResult {
        var record = LibraryRecordMapping.record(edited, keeping: nil)
        record.connection.id = original.id
        let changes = ConnectionSecretItem.teamEnvelopeItems.compactMap { item -> TeamSecretChangeArg? in
            guard let kind = item.teamEnvelopeKind, let value = secretChanges[item] else { return nil }
            return TeamSecretChangeArg(kind: kind, value: value.isEmpty ? nil : value)
        }
        return try await publish(to: destination) { engine, owner in
            try await engine.publishTeamConnectionEdit(
                expectedOwner: owner,
                teamId: original.teamID,
                connection: record,
                changes: changes
            )
        }
    }

    func publishConnections(
        _ connections: [DatabaseConnection],
        to destination: TeamLibraryDestination
    ) async throws(TeamLibraryPublishError) -> TeamLibraryPublishResult {
        let records = connections.map { LibraryRecordMapping.record($0, keeping: nil) }
        return try await publish(to: destination) { engine, owner in
            try await engine.publishTeamConnections(expectedOwner: owner, teamId: destination.teamID, connections: records)
        }
    }

    // Every saved query and folder this Mac holds, but for the ones on the move: the core removes what this Mac published
    // and no longer holds. `read` runs once the team's keys exist, which can take a trip to the browser.
    func publishSavedQueries(
        to destination: TeamLibraryDestination,
        _ read: @MainActor () async -> SavedQueryList
    ) async throws(TeamLibraryPublishError) -> TeamLibraryPublishResult {
        try await publish(to: destination) { engine, owner in
            var moving: Set<QueryItemKey>
            var saved: SavedQueryList
            repeat {
                await movesFinished()
                // Before the list: a move that ends in between left the list by then, and is only left out twice.
                moving = QueryMoveList(entries: try await engine.queryMoves(expectedOwner: owner).map(QueryMoveEntry.init))
                    .leftOutOfPublish
                saved = await read()
            } while !moves.running.isEmpty
            return try await engine.publishTeamSavedQueries(
                expectedOwner: owner,
                teamId: destination.teamID,
                folders: saved.folderArguments.filter { !moving.contains(QueryItemKey(kind: .folder, id: $0.id)) },
                queries: saved.queryArguments.filter { !moving.contains(QueryItemKey(kind: .query, id: $0.id)) }
            )
        }
    }

    // MARK: - Saved queries

    func handOverSavedQueries() async -> Bool {
        await pushSavedQueries()
    }

    func beginMove(_ places: Set<QueryItemPlace>) {
        moves.begin(places)
    }

    func endMove(_ places: Set<QueryItemPlace>) {
        moves.end(places)
        guard moves.running.isEmpty else { return }
        let waiters = moveWaiters
        moveWaiters = []
        for waiter in waiters {
            waiter.resume()
        }
    }

    // A publish of everything reads this Mac's list only once no move is half done in it.
    func movesFinished() async {
        while !moves.running.isEmpty {
            await withCheckedContinuation { moveWaiters.append($0) }
        }
    }

    // An edit for the sign-in `destination` was picked in, and the library read again after it.
    func onEngine<Value: Sendable>(
        for destination: TeamLibraryDestination,
        creatingKeysOf team: TeamLibraryTeam? = nil,
        _ call: (any TeamLibraryEngine, TeamLibraryOwnerArg) async throws -> Value
    ) async throws -> Value {
        guard let session = destination.sessionID, let owner = destination.owner, session == shownSession,
              account.access.state.sessionID == session else {
            throw TeamLibraryFailure.signedOut
        }
        publishing += 1
        status = .syncing
        defer {
            publishing -= 1
            if publishing == 0 {
                status = currentStatus
            }
        }
        do {
            let engine = try await source.engine()
            guard session == shownSession else { throw TeamLibraryFailure.signedOut }
            if let team {
                try await createKeys(for: team, through: engine)
                guard session == shownSession else { throw TeamLibraryFailure.signedOut }
            }
            let value = try await call(engine, owner)
            isContentCurrent = false
            await refresh()
            return value
        } catch {
            Self.logger.error("An edit of the team library failed: \(error.publicLogShape, privacy: .public)")
            isContentCurrent = false
            await refresh()
            throw error
        }
    }

    // Nil when this account can save to the team. The roles come from the first read of the teams, so it reads once more
    // before it says no.
    func saveBlock(of teamID: String) async -> TeamSaveBlock? {
        if editableTeamIDs.contains(teamID) { return nil }
        await readForBlockedSaves()
        if editableTeamIDs.contains(teamID) { return nil }
        guard account.access.state.isSignedIn else { return .signedOut }
        guard shownSession != nil else { return .noSeat }
        guard isContentCurrent else { return .unread(readFailure ?? .offline) }
        if writableTeams.contains(where: { $0.id == teamID }) { return .paused }
        guard let role = roles[teamID] else { return .noSeat }
        return role == nil ? .unread(.offline) : .viewer
    }

    // Nil once `content` is what the core holds now, read again when it wasn't.
    func unreadFailure() async -> TeamLibraryFailure? {
        guard !isContentCurrent else { return nil }
        await readForBlockedSaves()
        return isContentCurrent ? nil : readFailure ?? .offline
    }

    // One read for every save that waits on it: a read each would drop the other's answer.
    private func readForBlockedSaves() async {
        if let blockedSaveRead {
            await blockedSaveRead.value
            return
        }
        let read = Task { @MainActor in
            defer { blockedSaveRead = nil }
            var reading: Int
            repeat {
                reading = generation + 1
                await refresh()
                // A read the engine's signal started meanwhile drops this one's answer.
            } while shownSession != nil && reading != generation
        }
        blockedSaveRead = read
        await read.value
    }

    // The core leaves an item whose id the team holds twice, in another case, so one still listed was not deleted.
    func removeItems(
        _ items: [TeamLibraryItemRef],
        from destination: TeamLibraryDestination
    ) async throws(TeamLibraryPublishError) -> TeamLibraryPublishResult {
        try await publish(to: destination) { engine, owner in
            try await engine.removeTeamItems(expectedOwner: owner, teamId: destination.teamID, items: items)
        }
    }

    nonisolated static func result(
        of publish: TeamPublishInfo,
        inVault: Bool = false
    ) throws(TeamLibraryPublishError) -> TeamLibraryPublishResult {
        if publish.conflicts > 0 {
            return .conflicts(Int(publish.conflicts))
        }
        if publish.unsent > 0 {
            let failure = publish.problem.map(TeamLibraryFailure.init(code:)) ?? .offline
            guard failure.isRetryable || failure.waitsOnTeam else { throw .failed(inVault ? failure.inVault : failure) }
            return .queued(inVault ? failure.inVault : failure)
        }
        // Before the count: a change of a password alone counts no library edit when the password stayed here.
        if let leftOut = TeamPasswordsLeftOut(code: publish.secretsLeftOut) {
            return .publishedWithoutPasswords(Int(publish.edits), leftOut)
        }
        return publish.edits == 0 ? .unchanged : .published(Int(publish.edits))
    }

    private func publish(
        to destination: TeamLibraryDestination,
        _ call: (any TeamLibraryEngine, TeamLibraryOwnerArg) async throws -> TeamPublishInfo
    ) async throws(TeamLibraryPublishError) -> TeamLibraryPublishResult {
        guard let session = destination.sessionID, let owner = destination.owner, session == shownSession,
              account.access.state.sessionID == session else {
            throw .failed(.signedOut)
        }
        // The roles come from the engine's first read of the teams, which may not have answered yet.
        if !writableTeams.contains(where: { $0.id == destination.teamID }) {
            await refresh()
            guard session == shownSession else { throw .failed(.signedOut) }
        }
        guard let team = writableTeams.first(where: { $0.id == destination.teamID }) else { throw .notWritable }
        guard editableTeamIDs.contains(team.id) else { throw .failed(.licenseExpired) }
        publishing += 1
        status = .syncing
        defer {
            publishing -= 1
            if publishing == 0 {
                status = currentStatus
            }
        }
        let answer: Result<TeamPublishInfo, TeamLibraryPublishError>
        do {
            let engine = try await source.engine()
            guard session == shownSession else { throw TeamLibraryFailure.signedOut }
            if team.createsKeys {
                try await createKeys(for: team, through: engine)
                guard session == shownSession else { throw TeamLibraryFailure.signedOut }
            }
            answer = .success(try await call(engine, owner))
        } catch {
            answer = .failure(error as? TeamLibraryPublishError ?? .failed(TeamLibraryFailure(error)))
        }
        await refresh()
        switch answer {
        case .success(let publish):
            let result = try Self.result(of: publish, inVault: team.isVault)
            // The core answers the owner as anyone else, and only the owner can create the keys.
            let ownsMissingKeys = result == .queued(.noTeamKey) && writableTeams.contains { $0.id == team.id && $0.createsKeys }
            return ownsMissingKeys ? .queued(.keysNotCreated) : result
        case .failure(.failed(.writeForbidden)):
            throw .notWritable
        case .failure(let error):
            if case .failed(let failure) = error {
                Self.logger.error("Publishing to the team library failed: \(failure.logName, privacy: .public)")
            }
            throw error
        }
    }

    // The first publish to an encrypted team (core ADR 0152, New teams). Keys another of the owner's computers made at
    // the same time do as well.
    private func createKeys(for team: TeamLibraryTeam, through engine: any TeamLibraryEngine) async throws {
        do {
            try await stepUp.run { try await engine.createTeamKeys(team: team.id) }
        } catch {
            if case .Failed(let info)? = error as? CoreError, case .rejected(let code)? = info.sync, code == "create_only" { return }
            if let stepUp = StepUpRetry.failure(error) {
                throw stepUp == .canceled ? TeamLibraryPublishError.canceled : .failed(.keysNotCreated)
            }
            Self.logger.error("Creating the team keys for a first publish failed: \(error.publicLogShape, privacy: .public)")
            let failure = TeamLibraryFailure(error)
            throw failure == .refused ? TeamLibraryFailure.keysNotCreated : failure
        }
    }

    // Try Again in the notice: a pass now, since the engine's own next one may be minutes away.
    func sync() async {
        guard let session = shownSession, case .failed = status else { return }
        publishing += 1
        status = .syncing
        var failure: TeamLibraryFailure?
        do {
            try await source.engine().syncNow(why: .person)
        } catch {
            Self.logger.error("Syncing the team library failed: \(error.publicLogShape, privacy: .public)")
            failure = TeamLibraryFailure(error)
        }
        await refresh()
        publishing -= 1
        guard publishing == 0 else { return }
        if session == shownSession, let failure {
            status = .failed(failure)
        } else {
            status = currentStatus
        }
    }

    // MARK: - Sign Out

    // The edits Sign Out lists, read from the engine whatever shows. The failure says why they could not be read.
    func unsentChanges() async -> Result<TeamLibraryUnsentEdits, TeamLibraryFailure> {
        guard let owner else { return .failure(.unavailable) }
        do {
            return .success(TeamLibraryUnsentEdits(try await source.engine().unsentTeamEdits(expectedOwner: owner)))
        } catch {
            Self.logger.error("Listing the unsent Team Library edits failed: \(error.publicLogShape, privacy: .public)")
            return .failure(TeamLibraryFailure(error))
        }
    }

    // What was typed with others and never reached them. Nil when it could not be read.
    func unsentLiveTextCount() async -> Int? {
        guard owner != nil else { return 0 }
        do {
            return try await source.engine().unsentLiveTexts().count
        } catch {
            Self.logger.error("Listing the unsent live texts failed: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    // Upload: one pass now. What the team has still not taken comes back, with why.
    func upload() async -> (unsent: Result<TeamLibraryUnsentEdits, TeamLibraryFailure>, failure: TeamLibraryFailure?) {
        var failure: TeamLibraryFailure?
        do {
            try await source.engine().syncNow(why: .person)
        } catch {
            failure = TeamLibraryFailure(error)
        }
        await refresh()
        let left: TeamLibraryUnsentEdits
        switch await unsentChanges() {
        case .success(let listed):
            left = listed
        case .failure(let listing):
            return (.failure(listing), failure ?? listing)
        }
        guard !left.names.isEmpty, !left.areAllLost else { return (.success(left), nil) }
        let problem = lastStatuses.lazy.compactMap(\.problem).first.map(TeamLibraryFailure.init(code:))
        return (.success(left), failure ?? problem ?? .offline)
    }

    // The sign-out of `session`, then all of the account's Team Library data, verified gone: the engine's, through the
    // service of the sign-in that ends, which still deletes after it ended, and what earlier builds left. False when
    // any of it remains, which keeps Team Library off for that account until a later delete succeeds; nil when the
    // session ended another way first, so nothing was signed out or deleted.
    func signOut(session: String?, through signOut: @MainActor () async -> Void) async -> Bool? {
        let leaving = owner
        let engine = try? await source.engine()
        guard account.access.state.sessionID == session, account.access.state.isSignedIn else { return nil }
        await signOut()
        openedRows.forget { _ in true }
        var deleted = true
        if let engine, let leaving {
            do {
                try await engine.deleteTeamLibraryData(expectedOwner: leaving)
            } catch {
                Self.logger.error("Deleting the Team Library data failed: \(error.publicLogShape, privacy: .public)")
                deleted = false
            }
        } else if leaving != nil {
            deleted = false
        }
        if let leaving, !legacy.discard(for: leaving) {
            Self.logger.error("Deleting the earlier builds' Team Library files failed")
            deleted = false
        }
        if deleted, owner == leaving {
            owner = nil
            ownerUnsent = []
        }
        return deleted
    }

    nonisolated static func name(of edit: UnsentTeamEditInfo) -> String {
        let name = edit.name.flatMap { $0.isEmpty ? nil : $0 } ?? edit.item.id
        switch edit.state {
        case .pending, .waiting:
            return name
        case .conflict:
            return TeamLibraryUnsentChanges.conflicted(name)
        case .refused(let code):
            return TeamLibraryUnsentChanges.refused(name, because: TeamLibraryFailure(code: code))
        }
    }

    // MARK: - Sign-ins

    // The session ends for good the moment the account reports another sign-in or a sign-out of any kind: nothing of it
    // shows from here on.
    private func follow(_ state: AccountState) {
        guard state.isRestored else { return }
        let access = FeatureAccess.resolve(.teamLibrary, state: state)
        planTakesChanges = access == .available
        if !planTakesChanges {
            editableTeamIDs = []
            moveTeams = []
        }
        let session = state.isSignedIn && Self.shows(access, state: state) ? state.sessionID : nil
        if session != shownSession {
            generation += 1
            signIn += 1
            if shownSession != nil {
                ownerUnsent = unsent.map(Self.name(of:))
            }
            shownSession = session
            clear()
        } else if session == nil, !state.isSignedIn {
            // Personal conflicts show without Team Library, so a sign-out ends them too.
            conflicts.end()
        }
        let isLaunch = !hasRestored
        hasRestored = true
        guard let next = TeamLibraryOwnerArg(state), next != owner else {
            Task { await refresh() }
            return
        }
        let discarded = owner == nil ? [] : ownerUnsent
        owner = next
        ownerUnsent = []
        signIn += 1
        let adopted = signIn
        let isProduction = state.server.isProduction
        Task {
            await adopt(next, discarding: discarded, restoredAtLaunch: isLaunch, isProduction: isProduction, signIn: adopted)
            await refresh()
        }
    }

    private static func shows(_ access: ProFeatureAccess, state: AccountState) -> Bool {
        switch access {
        case .available: true
        // A Mac over the device limit reads as one without the feature, though no plan ended.
        case .notIncluded, .expired, .refreshFailed: state.answerStands && !state.isPastDeviceLimit
        case .signedOut, .interactiveSignInRequired: false
        }
    }

    // A sign-in by another owner deletes what the last one left on this Mac, so it never reaches this account.
    private func adopt(
        _ next: TeamLibraryOwnerArg,
        discarding discarded: [String],
        restoredAtLaunch: Bool,
        isProduction: Bool,
        signIn adopted: Int
    ) async {
        openedRows.forget { $0.account != Self.account(next) }
        do {
            try await source.deleteOtherOwners(keep: next)
            if !discarded.isEmpty {
                Self.logger.notice("Deleted \(discarded.count) Team Library edits another account left unsent")
                reportDiscarded(discarded)
            }
        } catch {
            Self.logger.error("Deleting another account's Team Library data failed: \(error.publicLogShape, privacy: .public)")
        }
        // Another sign-in meanwhile adopts its own owner; this one's earlier library waits for its next launch.
        guard adopted == signIn else { return }
        await importEarlierLibraries(for: next, restoredAtLaunch: restoredAtLaunch, isProduction: isProduction, signIn: adopted)
    }

    // The library 0.88 kept, once and only for the sign-in the core restores at launch, and what 0.89 knew of the
    // items this Mac published: handed to the core, which pushes them against the versions they were made on.
    private func importEarlierLibraries(
        for owner: TeamLibraryOwnerArg,
        restoredAtLaunch: Bool,
        isProduction: Bool,
        signIn adopted: Int
    ) async {
        // Nil when a file could not be read: everything stays for this owner's next launch.
        guard let teams = legacy.take(for: owner, restoredAtLaunch: restoredAtLaunch, isProduction: isProduction) else { return }
        guard !teams.isEmpty else {
            legacy.imported(for: owner)
            return
        }
        do {
            let engine = try await source.engine()
            guard adopted == signIn else { return }
            try await engine.importTeamLibrary(expectedOwner: owner, teams: teams)
            legacy.imported(for: owner)
        } catch {
            Self.logger.error("Importing the earlier Team Library failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    // What a team connection's tables and windows keep on this Mac goes with its row.
    func opened(_ connection: DatabaseConnection) {
        guard let owner, let held = content.connection(rowID: connection.id) else { return }
        openedRows.record(.init(id: connection.id, account: Self.account(owner), team: held.teamID))
    }

    // A team this account left, and a connection its team deleted. A team says so only once it was read and shows all
    // it has, and the account left one only when the server's answer no longer names it: `scopes` is empty until then.
    private func forgetGoneRows(
        held: [TeamLibraryTeamInfo],
        statuses: [TeamScopeStatusInfo],
        scopes: Set<String>,
        encryption: [String: TeamEncryptionStatus]
    ) {
        let teams = Set(held.map(\.teamId))
        let read = teams.intersection(statuses.filter { $0.lastSyncedMs != nil }.map(\.teamId))
        let listed = Set(TeamLibraryContent(teams: held).connections.map(\.connection.id))
        openedRows.forget { row in
            guard scopes.contains(row.team) else { return !scopes.isEmpty }
            return read.contains(row.team) && encryption[row.team]?.mayMissItems != true && !listed.contains(row.id)
        }
    }

    private static func account(_ owner: TeamLibraryOwnerArg) -> String {
        "\(owner.apiOrigin)|\(owner.accountId)"
    }

    private func clear() {
        if content != .empty {
            content = .empty
            AppEvents.shared.teamLibraryDidUpdate.send()
        }
        writableTeams = []
        unsent = []
        keptEdits = []
        copiedKeptEdits = []
        lastStatuses = []
        encryption = [:]
        waits = []
        history = [:]
        moves.entries = []
        editableTeamIDs = []
        moveTeams = []
        vaults = []
        vaultScopes = []
        ownedTeamIDs = []
        liveVaultIDs = []
        keptLiveTexts = []
        roles = [:]
        readFailure = nil
        unsentFailure = nil
        isContentCurrent = false
        teamNames = [:]
        status = .idle
        conflicts.end()
        forgetSecrets()
    }

    private func commit(
        teams held: [TeamLibraryTeamInfo],
        statuses: [TeamScopeStatusInfo],
        scopes: Set<String>,
        unsent reading: Result<[UnsentTeamEditInfo], TeamLibraryFailure>,
        encryption: [String: TeamEncryptionStatus],
        vaultKeys: [String: VaultKeyInfo],
        moves: [QueryMoveEntry]
    ) {
        // The core keeps a team this account left for the edits still unsent, without a role.
        let teams = planTakesChanges ? held : held.filter { $0.role != nil }
        let next = TeamLibraryContent(teams: teams)
        var unsent = self.unsent
        var unsentFailure: TeamLibraryFailure?
        switch reading {
        case .success(let edits): unsent = edits
        case .failure(let failure): unsentFailure = failure
        }
        // An open tab follows the content and what holds its own save back, so the two are set before it hears of either.
        let isNews = next != content || unsent != self.unsent || unsentFailure != self.unsentFailure || !isContentCurrent
        self.unsentFailure = unsentFailure
        isContentCurrent = true
        readFailure = nil
        roles = Dictionary(teams.map { ($0.teamId, $0.role) }, uniquingKeysWith: { first, _ in first })
        if unsent != self.unsent {
            self.unsent = unsent
        }
        if next != content {
            // An open window keeps no password to reconnect with once its connection left the library.
            let gone = Set(content.connections.map(\.connection.id)).subtracting(next.connections.map(\.connection.id))
            content = next
            if !gone.isEmpty {
                forgetRowSecrets(Array(gone))
            }
        }
        forgetGoneRows(held: held, statuses: statuses, scopes: scopes, encryption: encryption)
        let paused = Set(planTakesChanges ? statuses.filter(\.pullOnly).map(\.teamId) : teams.map(\.teamId))
        let listed = TeamLibraryVault.list(of: teams, paused: paused)
        let vaultsChanged = listed != vaults
        if vaultsChanged {
            vaults = listed
        }
        let names = Dictionary(
            vaultScopes.map { ($0.id, $0.name) } + keptEdits.compactMap { kept in kept.name.map { (kept.id, $0) } },
            uniquingKeysWith: { first, _ in first }
        )
        let kept = TeamLibraryKeptEdits.list(of: unsent, names: names)
        if kept != keptEdits {
            keptEdits = kept
        }
        let scopes = TeamLibraryScope.list(of: teams, paused: paused)
        if scopes != vaultScopes {
            vaultScopes = scopes
        }
        teamNames = Dictionary(
            teams.compactMap { team in team.name.map { (team.teamId, $0) } } + listed.map { ($0.id, $0.title) },
            uniquingKeysWith: { _, last in last }
        )
        if isNews || vaultsChanged {
            AppEvents.shared.teamLibraryDidUpdate.send()
        }
        var writers: [String: String] = [:]
        for team in teams {
            for item in team.items {
                guard let writer = TeamLibraryContent.writer(of: item) else { continue }
                let key = TeamLibraryConflictsModel.writerKey(
                    scope: team.teamId, kind: TeamLibraryContent.wireKind(item.kind), id: item.id
                )
                writers[key] = writer
            }
        }
        conflicts.name(teamNames, writers: writers)
        let writable = teams.filter(\.canWrite)
            .map {
                TeamLibraryTeam(
                    id: $0.teamId,
                    name: teamNames[$0.teamId] ?? String(localized: "Team Library"),
                    syncsPasswords: $0.syncsPasswords,
                    // Whoever made a later vault creates its key on the vault's page, through another call.
                    createsKeys: $0.role == .owner && $0.vaultOf == nil && encryption[$0.teamId]?.access == .noTeamKey,
                    isVault: $0.vaultOf != nil
                )
            }
            .sorted { ($0.name, $0.id) < ($1.name, $1.id) }
        if writable != writableTeams {
            writableTeams = writable
        }
        if encryption != self.encryption {
            self.encryption = encryption
        }
        let waiting = Self.waits(teams: teams, statuses: statuses, encryption: encryption, vaultKeys: vaultKeys, names: teamNames)
        if waiting != waits {
            waits = waiting
        }
        if moves != self.moves.entries {
            self.moves.entries = moves
        }
        ownedTeamIDs = Set(teams.filter { $0.role == .owner }.map(\.teamId))
        let editable = Set(writable.map(\.id)).subtracting(paused)
        if editable != editableTeamIDs {
            editableTeamIDs = editable
        }
        let held = Set(waiting.filter(\.reason.holdsMoves).map(\.teamID))
        let movable = writable.filter { editable.contains($0.id) && ($0.createsKeys || !held.contains($0.id)) }
        if movable != moveTeams {
            moveTeams = movable
        }
        lastStatuses = statuses
        if publishing == 0 {
            status = currentStatus
        }
    }

    private var currentStatus: TeamLibrarySyncStatus {
        guard planTakesChanges else { return vaultScopes.isEmpty ? .idle : .failed(.licenseExpired) }
        return Self.status(of: lastStatuses, besides: Set(waits.filter { !$0.reason.yieldsToOthers }.map(\.teamID)))
    }

    nonisolated private static func problem(of teamID: String, in statuses: [TeamScopeStatusInfo]) -> String? {
        statuses.lazy.filter { $0.teamId == teamID }.compactMap(\.problem).first
    }

    // An undone team stays one on its page while its state isn't read, so its owner can always turn encryption on again.
    nonisolated private static func encryption(_ status: TeamEncryptionStatus, problem: String?) -> TeamEncryptionStatus {
        guard status.state == nil, problem.map(TeamLibraryFailure.init(code:)) == .sealingUndone else { return status }
        var undone = status
        undone.state = .undone
        return undone
    }

    nonisolated static func waits(
        teams: [TeamLibraryTeamInfo],
        statuses: [TeamScopeStatusInfo],
        encryption: [String: TeamEncryptionStatus],
        vaultKeys: [String: VaultKeyInfo] = [:],
        names: [String: String] = [:]
    ) -> [TeamLibraryWait] {
        let waiting = teams.compactMap { team -> TeamLibraryWait? in
            let problem = Self.problem(of: team.teamId, in: statuses)
            let status = encryption[team.teamId] ?? .unknown
            guard let reason = TeamLibraryWait.reason(
                status: status,
                role: team.role,
                problem: problem,
                vaultKey: vaultKeys[team.teamId]
            ) else { return nil }
            return TeamLibraryWait(
                teamID: team.teamId,
                teamName: names[team.teamId] ?? team.name ?? String(localized: "Team Library"),
                role: team.role,
                reason: reason,
                vaultOf: team.vaultOf
            )
        }
        .sorted { ($0.teamName, $0.teamID) < ($1.teamName, $1.teamID) }
        return waiting.filter { !$0.reason.yieldsToOthers } + waiting.filter { $0.reason.yieldsToOthers }
    }

    // A member that only reads is no failure; a team past its license's grace is, since its edits wait.
    // What a team in `waiting` waits for has a notice of its own.
    nonisolated static func status(
        of statuses: [TeamScopeStatusInfo],
        besides waiting: Set<String> = []
    ) -> TeamLibrarySyncStatus {
        if let problem = statuses.lazy.filter({ !waiting.contains($0.teamId) }).compactMap(\.problem).first {
            return .failed(TeamLibraryFailure(code: problem))
        }
        if statuses.contains(where: \.pullOnly) {
            return .failed(.licenseExpired)
        }
        guard let last = statuses.compactMap(\.lastSyncedMs).max() else { return .idle }
        return .synced(Date(timeIntervalSince1970: TimeInterval(last) / 1_000))
    }
}
