// What the review lists is what runs, and only while the server still holds what it was generated from. A typed
// password reaches the server and nothing else.

import Foundation
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

private struct PrincipalReadRefused: Error {}

private struct QuotedStatementError: LocalizedError {
    let message: String

    var errorDescription: String? { message }
}

private struct ServerError: PluginDriverError {
    let pluginErrorMessage: String
    var pluginErrorCode: Int?
    var pluginSqlState: String?
}

// Keeps the column grants and roles it last read, as the Dameng driver's `fetchGrants` and `fetchPrincipals` do, and
// grants the columns back after a table revoke.
private final class StatefulPrincipalDriver: PluginDriverStub, PluginPrincipalManagement, @unchecked Sendable {
    private struct State {
        var holdsTable = true
        var tableIsGrantable = false
        var ownerHoldsTable = false
        var ownerTableIsGrantable = false
        var serverColumns: [String]
        var serverRoles: Set<String> = []
        var readColumns: [String] = []
        var readRoles: Set<String> = []
        var memberOf: [PluginPrincipalRef: [String]] = [:]
        var dropped: Set<PluginPrincipalRef> = []
        var refusesReads = false
        var refusesGrantReads = false
        var reportsLoss = false
        var failure: (prefix: String, message: String)?
        var readHold: (reached: AsyncGate, release: AsyncGate)?
        var database: String?
        var refusal: String?
        var databaseAfterFailure: String?
        var transactionState = PluginSessionTransactionState.idle
        var keepsRefusedRollbackOpen = false
        var events: [String] = []
        var executed: [String] = []
    }

    static let user = PluginPrincipalRef(name: "U")
    static let owner = PluginPrincipalRef(name: "V")
    static let table = PluginPrivilegeScope.table(database: "HR", schema: nil, table: "EMP")
    static let listed = [PluginPrincipalInfo(ref: user), PluginPrincipalInfo(ref: owner)]

    let rollsBackPrincipalStatements: Bool
    private let columnsAreGrantable: Bool
    private let lock = NSLock()
    private var state: State

    init(columns: [String] = [], columnsAreGrantable: Bool = false, rollsBack: Bool = false) {
        state = State(serverColumns: columns)
        self.columnsAreGrantable = columnsAreGrantable
        rollsBackPrincipalStatements = rollsBack
    }

    var executed: [String] { lock.withLock { state.executed } }
    var events: [String] { lock.withLock { state.events } }

    func setColumns(_ columns: [String]) { lock.withLock { state.serverColumns = columns } }
    // Kept by the driver beside the list and the grants, so the host does not compare it.
    func setRoles(_ roles: Set<String>) { lock.withLock { state.serverRoles = roles } }
    // Another admin's GRANT R TO U.
    func setMemberships(_ roles: [String], of principal: PluginPrincipalRef = user) {
        lock.withLock { state.memberOf[principal] = roles }
    }
    func setOwnerTableGrant(held: Bool, grantable: Bool = false) {
        lock.withLock {
            state.ownerHoldsTable = held
            state.ownerTableIsGrantable = grantable
        }
    }
    func dropOnServer(_ principal: PluginPrincipalRef) { lock.withLock { _ = state.dropped.insert(principal) } }
    func refuseReads() { lock.withLock { state.refusesReads = true } }
    func refuseGrantReads() { lock.withLock { state.refusesGrantReads = true } }
    // Another admin's GRANT ... WITH GRANT OPTION, or REVOKE, on the table.
    func setTableGrant(held: Bool, grantable: Bool = false) {
        lock.withLock {
            state.holdsTable = held
            state.tableIsGrantable = grantable
        }
    }

    // The next read of the list opens `reached`, then waits for `release`.
    func holdNextRead() -> (reached: AsyncGate, release: AsyncGate) {
        let hold = (reached: AsyncGate(), release: AsyncGate())
        lock.withLock { state.readHold = hold }
        return hold
    }

    func reportLoss() { lock.withLock { state.reportsLoss = true } }
    // Another tab's USE, or Oracle's ALTER SESSION SET CONTAINER, on the shared session.
    func moveDatabase(_ database: String?) { lock.withLock { state.database = database } }
    var listReads: Int { lock.withLock { state.events.count { $0 == "list" } } }

    func principalDatabase() async throws -> String? {
        lock.withLock { state.database }
    }
    func refuseStatements(_ reason: String?) { lock.withLock { state.refusal = reason } }
    func setTransactionState(_ transactionState: PluginSessionTransactionState) {
        lock.withLock { state.transactionState = transactionState }
    }
    func sessionTransactionState() async -> PluginSessionTransactionState {
        lock.withLock { state.transactionState }
    }
    // Another tab's USE lands between the failed statement and the list read after it.
    func moveDatabase(afterFailureTo database: String) { lock.withLock { state.databaseAfterFailure = database } }
    func principalStatementsRefusal() async throws -> String? {
        lock.withLock { state.refusal }
    }
    func fail(statementsStartingWith prefix: String, with message: String) {
        lock.withLock { state.failure = (prefix, message) }
    }

    // The server refuses the ROLLBACK and the transaction its BEGIN opened stays.
    func keepRefusedRollbackOpen() { lock.withLock { state.keepsRefusedRollbackOpen = true } }

    var hasLostConnection: Bool { lock.withLock { state.reportsLoss } }

    func ping() async throws {
        lock.withLock { state.events.append("ping") }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        let failure: String? = lock.withLock {
            state.events.append("execute")
            if state.keepsRefusedRollbackOpen {
                if query == "BEGIN" { state.transactionState = .inTransaction }
                if query == "ROLLBACK" { return "current transaction cannot be rolled back" }
            }
            if let failure = state.failure, query.hasPrefix(failure.prefix) {
                if let moved = state.databaseAfterFailure { state.database = moved }
                return failure.message
            }
            state.executed.append(query)
            if query.hasPrefix("REVOKE SELECT ON HR.EMP FROM U") {
                state.holdsTable = false
                state.serverColumns = []
            }
            let words = query.components(separatedBy: " ")
            if query.hasPrefix("GRANT SELECT ("), words.count > 6, words[6] == "U" {
                let column = words[2].trimmingCharacters(in: CharacterSet(charactersIn: "()"))
                if !state.serverColumns.contains(column) { state.serverColumns.append(column) }
            }
            return nil
        }
        if let failure { throw QuotedStatementError(message: failure) }
        return .empty
    }

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] {
        let hold: (reached: AsyncGate, release: AsyncGate)? = lock.withLock {
            defer { state.readHold = nil }
            return state.readHold
        }
        if let hold {
            await hold.reached.open()
            await hold.release.wait()
        }
        let (refused, memberOf, dropped) = lock.withLock {
            state.events.append("list")
            state.readRoles = state.serverRoles
            return (state.refusesReads, state.memberOf, state.dropped)
        }
        if refused { throw PrincipalReadRefused() }
        return [Self.user, Self.owner]
            .filter { !dropped.contains($0) }
            .map { PluginPrincipalInfo(ref: $0, memberOf: memberOf[$0] ?? []) }
    }
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog { PluginPrivilegeCatalog() }

    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] {
        let read: (refused: Bool, holdsTable: Bool, grantable: Bool, columns: [String]) = lock.withLock {
            guard principal == Self.user else {
                return (state.refusesGrantReads, state.ownerHoldsTable, state.ownerTableIsGrantable, [])
            }
            state.readColumns = state.serverColumns
            return (state.refusesGrantReads, state.holdsTable, state.tableIsGrantable, state.serverColumns)
        }
        if read.refused { throw PrincipalReadRefused() }
        let table = PluginGrantInfo(privilege: "SELECT", scope: Self.table, isGrantable: read.grantable)
        return (read.holdsTable ? [table] : []) + read.columns.map(columnGrant)
    }

    private func columnGrant(_ column: String) -> PluginGrantInfo {
        PluginGrantInfo(
            privilege: "SELECT",
            scope: .column(database: "HR", schema: nil, table: "EMP", column: column),
            isGrantable: columnsAreGrantable
        )
    }

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? {
        ["CREATE USER \(definition.ref.name) IDENTIFIED BY '\(Self.escaped(definition.password ?? ""))'"]
            + definition.memberOf.map { "GRANT \($0) TO \(definition.ref.name)" }
    }

    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? {
        let name = old.ref.name
        let password = new.password.map { ["ALTER USER \(name) IDENTIFIED BY '\(Self.escaped($0))' ACCOUNT LOCK"] } ?? []
        // As SQL Server turns a database user's login off and on.
        let login = old.canLogin == new.canLogin ? [] : [new.canLogin ? "GRANT CONNECT TO \(name)" : "REVOKE CONNECT FROM \(name)"]
        return password + login + new.memberOf.filter { !old.memberOf.contains($0) }.map { "GRANT \($0) TO \(name)" }
    }

    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? {
        guard !lock.withLock({ state.readRoles.contains(principal.name) }) else { return nil }
        return ["ALTER USER \(principal.name) IDENTIFIED BY '\(Self.escaped(password))'"]
    }

    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? {
        ["DROP USER \(principal.name)"]
    }

    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        changeSet.grantsToAdd.compactMap { grant in
            grant.scope.columnName.map {
                "GRANT SELECT (\($0)) ON HR.EMP TO \(changeSet.principal.name)" + (grant.isGrantable ? " WITH GRANT OPTION" : "")
            }
        }
    }

    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        let columns = changeSet.principal == Self.user ? lock.withLock { state.readColumns } : []
        let regrants = PluginPrincipalChangeSet(principal: changeSet.principal, grantsToAdd: columns.map(columnGrant))
        // A grant the grantee passed on goes with the grants made from it.
        let cascade = changeSet.grantsToRemove.contains { $0.isGrantable } ? " CASCADE" : ""
        return ["REVOKE SELECT ON HR.EMP FROM \(changeSet.principal.name)\(cascade)"] + (generateGrantSQL(changeSet: regrants) ?? [])
    }

    private static func escaped(_ value: String) -> String {
        value.replacingOccurrences(of: "'", with: "''")
    }
}

@MainActor
private func withPrincipals(
    _ driver: StatefulPrincipalDriver,
    type: DatabaseType = .postgresql,
    _ body: (UsersRolesViewModel, DatabaseConnection) async throws -> Void
) async throws {
    let connection = TestFixtures.makeConnection(type: type)
    DatabaseManager.shared.injectSession(
        ConnectionSession(connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)),
        for: connection.id
    )
    defer { DatabaseManager.shared.removeSession(for: connection.id) }
    try await body(UsersRolesViewModel(connectionId: connection.id, databaseType: type), connection)
}

private func makeReview(
    _ changes: [PrincipalChange],
    on driver: StatefulPrincipalDriver
) throws -> PrincipalStatementGenerator.Review {
    try PrincipalStatementGenerator(driver: driver).review(
        changes: changes,
        baseline: PrincipalBaseline(principals: StatefulPrincipalDriver.listed, grants: [:])
    )
}

@MainActor
struct PrincipalReviewStateTests {
    private let user = StatefulPrincipalDriver.user
    private let owner = StatefulPrincipalDriver.owner
    private let revoke = "REVOKE SELECT ON HR.EMP FROM U"
    private let regrantSalary = "GRANT SELECT (SALARY) ON HR.EMP TO U"
    private let salary = PluginPrivilegeScope.column(database: "HR", schema: nil, table: "EMP", column: "SALARY")

    private func stageRevoke(on viewModel: UsersRolesViewModel) async {
        await viewModel.load()
        await viewModel.loadGrants(for: user)
        viewModel.changeManager.setGranted(
            false,
            privilege: "SELECT",
            scope: StatefulPrincipalDriver.table,
            for: user
        )
    }

    private func confirm(
        _ viewModel: UsersRolesViewModel,
        while change: () -> Void
    ) async throws {
        let gate = HeldExecutionGate()
        let apply = Task { await viewModel.executePendingChanges(gate: gate) }
        try await waitUntil { gate.askedCount == 1 }
        change()
        await gate.answer(allowing: true)
        await apply.value
    }

    @Test("A grant taken away after the user was loaded is read again, and the review applies the staged work to it")
    func staleListRebasesTheReview() async throws {
        let driver = StatefulPrincipalDriver(columns: ["SALARY"])
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            driver.setColumns([])

            await viewModel.requestApply()

            #expect(viewModel.activeSheet?.id == "review")
            #expect(viewModel.previewSQL == [revoke])
            #expect(viewModel.applyFailure == nil)
            #expect(viewModel.reviewNotice != nil)
            #expect(viewModel.reviewWarning == viewModel.reviewNotice)
        }
    }

    @Test("State that changed while the confirmation waited runs nothing and leaves nothing to copy or save")
    func changeDuringTheConfirmationStopsTheApply() async throws {
        let driver = StatefulPrincipalDriver(columns: ["SALARY"])
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == [revoke, regrantSalary])

            try await confirm(viewModel) { driver.setColumns([]) }

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == PrincipalReviewOutdatedError().localizedDescription)
            #expect(viewModel.previewSQL.isEmpty)
            #expect(viewModel.editorScript == .empty)
            #expect(viewModel.activeSheet?.id == "review")
            #expect(viewModel.hasChanges)

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed.isEmpty)
        }
    }

    @Test("Unchanged state runs the reviewed statements")
    func unchangedStateRunsTheReview() async throws {
        let driver = StatefulPrincipalDriver(columns: ["SALARY"])
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.requestApply()
            let gate = RequestRecordingGate(allows: true)

            await viewModel.executePendingChanges(gate: gate)

            #expect(driver.executed == [revoke, regrantSalary])
            let asked = await gate.requests.map(\.sql)
            #expect(asked == ["\(revoke)\n\(regrantSalary)"])
            #expect(viewModel.applyFailure == nil)
        }
    }

    @Test("A confirmed review runs as it was reviewed, not as the driver would write it now")
    func reviewRunsAsReviewed() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()

            try await confirm(viewModel) { driver.setRoles(["U"]) }

            #expect(driver.executed == ["ALTER USER U IDENTIFIED BY 's3cret'"])
            #expect(viewModel.applyFailure == nil)
        }
    }

    @Test("A membership another admin gave while the confirmation waited runs nothing")
    func membershipChangedDuringTheConfirmation() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.stageAttributes(PluginPrincipalDefinition(ref: user, memberOf: ["R"]), for: user)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == ["GRANT R TO U"])

            try await confirm(viewModel) { driver.setMemberships(["R"]) }

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == PrincipalReviewOutdatedError().localizedDescription)
        }
    }

    @Test("A grant option given while the confirmation waited runs nothing")
    func grantOptionGivenDuringTheConfirmation() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == [revoke])

            try await confirm(viewModel) { driver.setTableGrant(held: true, grantable: true) }

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == PrincipalReviewOutdatedError().localizedDescription)
            #expect(viewModel.previewSQL.isEmpty)
        }
    }

    @Test("An account dropped while the confirmation waited runs nothing")
    func principalDroppedDuringTheConfirmation() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()

            try await confirm(viewModel) { driver.dropOnServer(user) }

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == PrincipalReviewOutdatedError().localizedDescription)
        }
    }

    @Test("Turning a login off, which SQL Server writes as REVOKE CONNECT, runs nothing once the account's grants changed")
    func loginTurnedOffChecksTheGrants() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.stageAttributes(PluginPrincipalDefinition(ref: user, canLogin: false), for: user)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == ["REVOKE CONNECT FROM U"])

            try await confirm(viewModel) { driver.setTableGrant(held: true, grantable: true) }

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == PrincipalReviewOutdatedError().localizedDescription)
        }
    }

    @Test("A list that changed is reported even when a grant read fails after it")
    func listChangeIsFoundBeforeAFailedGrantRead() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.requestApply()

            try await confirm(viewModel) {
                driver.setMemberships(["R"], of: owner)
                driver.refuseGrantReads()
            }

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == PrincipalReviewOutdatedError().localizedDescription)
            #expect(viewModel.previewSQL.isEmpty)
        }
    }

    @Test("A grant read that fails after the confirmation leaves nothing to save")
    func failedGrantReadLeavesNothingToSave() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.requestApply()

            try await confirm(viewModel) { driver.refuseGrantReads() }

            #expect(driver.executed.isEmpty)
            let reason = PrincipalReadRefused().localizedDescription
            #expect(viewModel.applyFailure == PrincipalReviewUncheckedError(reason: reason).localizedDescription)
            #expect(viewModel.previewSQL.isEmpty)
        }
    }

    @Test("A review that finds grants changed reads them again and revokes as the server holds them now")
    func rebasedReviewReadsTheGrantsAgain() async throws {
        let driver = StatefulPrincipalDriver()
        driver.setOwnerTableGrant(held: true)
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.loadGrants(for: owner)
            viewModel.changeManager.setGranted(false, privilege: "SELECT", scope: StatefulPrincipalDriver.table, for: owner)
            await viewModel.load(forceReload: true)
            await viewModel.loadGrants(for: owner)
            driver.setTableGrant(held: false)
            driver.setOwnerTableGrant(held: true, grantable: true)

            await viewModel.requestApply()

            #expect(viewModel.applyFailure == nil)
            #expect(viewModel.previewSQL == ["REVOKE SELECT ON HR.EMP FROM V CASCADE"])
        }
    }

    @Test("A read that fails after the confirmation runs nothing")
    func failedReadRunsNothing() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { _, connection in
            let review = try makeReview([.drop(ref: user, options: PluginPrincipalDropOptions())], on: driver)
            driver.refuseReads()

            await #expect(throws: PrincipalReviewUncheckedError.self) {
                try await DatabaseManager.shared.executePrincipalChanges(
                    review, databaseType: .postgresql, connectionId: connection.id, gate: AlwaysAllowGate()
                )
            }
            #expect(driver.executed.isEmpty)
        }
    }

    @Test("A revoke staged on a user whose grants a refresh dropped is still in the review")
    func reviewKeepsARevokeAfterARefresh() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await stageRevoke(on: viewModel)
            await viewModel.load(forceReload: true)

            await viewModel.requestApply()

            #expect(viewModel.previewSQL == [revoke])
        }
    }

    @Test("The batch checks, reads and runs in one turn of the session")
    func batchHoldsTheSessionTurn() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, connection in
            await viewModel.load()
            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            await viewModel.requestApply()
            let key = DatabaseManager.shared.browsedGateKey(for: connection.id)
            let hold = driver.holdNextRead()

            let apply = Task { await viewModel.executePendingChanges(gate: AlwaysAllowGate()) }
            await hold.reached.wait()
            #expect(DatabaseManager.shared.sessionDriverGate.isHeld(key))
            await hold.release.open()
            await apply.value

            #expect(driver.executed == ["DROP USER V"])
            #expect(!DatabaseManager.shared.sessionDriverGate.isHeld(key))
        }
    }

    @Test("A connection the driver reports lost is checked before anything is read or run")
    func lostConnectionIsCheckedFirst() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { _, connection in
            let review = try makeReview([.drop(ref: user, options: PluginPrincipalDropOptions())], on: driver)
            driver.reportLoss()

            try await DatabaseManager.shared.executePrincipalChanges(
                review, databaseType: .postgresql, connectionId: connection.id, gate: AlwaysAllowGate()
            )

            #expect(Array(driver.events.prefix(4)) == ["ping", "ping", "list", "execute"])
        }
    }

    @Test("A connection known to be gone is refused before anyone is asked")
    func unreachableConnectionIsRefused() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { _, connection in
            let review = try makeReview([.drop(ref: user, options: PluginPrincipalDropOptions())], on: driver)
            DatabaseManager.shared.markSessionUnreachable(
                connection.id,
                startedWith: DatabaseManager.shared.driver(for: connection.id),
                info: ConnectionFailureInfo(message: "gone")
            )
            let gate = RequestRecordingGate(allows: true)

            await #expect(throws: DatabaseError.self) {
                try await DatabaseManager.shared.executePrincipalChanges(
                    review, databaseType: .postgresql, connectionId: connection.id, gate: gate
                )
            }
            let asked = await gate.requests
            #expect(asked.isEmpty)
            #expect(driver.events.isEmpty)
        }
    }
}

// The list belongs to the database it was read in, and a batch that stopped part way left the server changed.
@MainActor
struct PrincipalSaveRecoveryTests {
    private let user = StatefulPrincipalDriver.user
    private let owner = StatefulPrincipalDriver.owner
    private let maskedPassword = "ALTER USER U IDENTIFIED BY '<password>'"

    @Test("A list read in one database refuses its review, its save and its grant reads once the session is in another")
    func movedSessionIsRefused() async throws {
        let driver = StatefulPrincipalDriver()
        driver.moveDatabase("A")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == [maskedPassword])
            let moved = PrincipalDatabaseMovedError(listed: "A", found: "B").localizedDescription

            driver.moveDatabase("B")
            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure == moved)
            #expect(viewModel.hasChanges)

            viewModel.activeSheet = nil
            await viewModel.requestApply()
            #expect(viewModel.activeSheet == nil)
            #expect(viewModel.actionError == moved)

            await viewModel.loadGrants(for: owner)
            #expect(viewModel.grantsError(for: owner) == moved)
            #expect(!viewModel.changeManager.hasLoadedGrants(for: owner))
        }
    }

    @Test("A session that cannot take the statements refuses the review and the save before any read")
    func refusedSessionReadsNothing() async throws {
        let driver = StatefulPrincipalDriver()
        let reason = "IMPLICIT_TRANSACTIONS is on"
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == [maskedPassword])

            driver.refuseStatements(reason)
            let reads = driver.events.count
            await viewModel.executePendingChanges(gate: AlwaysAllowGate())
            #expect(driver.executed.isEmpty)
            #expect(driver.events.count == reads)
            #expect(viewModel.applyFailure?.contains(reason) == true)
            #expect(viewModel.hasChanges)

            viewModel.activeSheet = nil
            await viewModel.requestApply()
            #expect(viewModel.activeSheet == nil)
            #expect(driver.events.count == reads)
            #expect(viewModel.actionError?.contains(reason) == true)
        }
    }

    @Test("A transaction open on the session refuses the review before it reads anything, and the save before it runs")
    func openTransactionRefusesReviewAndSave() async throws {
        let driver = StatefulPrincipalDriver()
        let notice = try #require(PluginSessionTransactionState.inTransaction.openTransactionNotice)
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()
            #expect(viewModel.previewSQL == [maskedPassword])

            driver.setTransactionState(.inTransaction)
            await viewModel.executePendingChanges(gate: AlwaysAllowGate())
            #expect(driver.executed.isEmpty)
            #expect(viewModel.applyFailure?.contains(notice) == true)
            #expect(viewModel.hasChanges)

            viewModel.activeSheet = nil
            let reads = driver.events.count
            await viewModel.requestApply()
            #expect(viewModel.activeSheet == nil)
            #expect(driver.events.count == reads)
            #expect(viewModel.actionError?.contains(notice) == true)
        }
    }

    @Test("A COMMIT whose reply the connection lost is reported as unconfirmed, and nothing is staged again")
    func lostCommitIsUnconfirmed() async throws {
        let driver = StatefulPrincipalDriver(rollsBack: true)
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()
            driver.fail(statementsStartingWith: "COMMIT", with: "server closed the connection unexpectedly")

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed == ["BEGIN", "ALTER USER U IDENTIFIED BY 's3cret'"])
            #expect(!viewModel.hasChanges)
            let report = try #require(viewModel.applyFailure ?? viewModel.actionError)
            #expect(report.contains("cannot tell whether the change was kept"))
            #expect(report.hasSuffix("Ran:\n\(maskedPassword)"))
        }
    }

    @Test("A statement the server refuses inside the save's transaction rolls it back and keeps the staged work")
    func refusedStatementRollsBack() async throws {
        let driver = StatefulPrincipalDriver(rollsBack: true)
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            await viewModel.requestApply()
            driver.fail(statementsStartingWith: "DROP USER", with: "role V owns objects")

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed == ["BEGIN", "ALTER USER U IDENTIFIED BY 's3cret'", "ROLLBACK"])
            #expect(viewModel.hasChanges)
            #expect(viewModel.applyFailure == "role V owns objects")
        }
    }

    @Test("A batch whose ROLLBACK the server refused clears the staged work and leaves the list unread while the transaction is open")
    func leftOpenBatchWaitsToReadTheList() async throws {
        let driver = StatefulPrincipalDriver(rollsBack: true)
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            await viewModel.requestApply()
            driver.fail(statementsStartingWith: "DROP USER", with: "role V owns objects")
            driver.keepRefusedRollbackOpen()

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed == ["BEGIN", "ALTER USER U IDENTIFIED BY 's3cret'"])
            #expect(!viewModel.hasChanges)
            // The save reads the list before it runs; the refused ROLLBACK is the last statement, and no read follows it.
            let events = driver.events
            let lastStatement = try #require(events.lastIndex(of: "execute"))
            #expect(!events[lastStatement...].contains("list"))
            let report = try #require(viewModel.applyFailure)
            #expect(report.contains("still open on this connection"))
            #expect(report.contains("Refresh the list once the transaction ends."))
            #expect(report.hasSuffix("Ran:\n\(maskedPassword)\nFailed:\nDROP USER V"))
        }
    }

    @Test("A refresh in another database closes a sheet opened on the first")
    func movedRefreshClosesTheSheet() async throws {
        let driver = StatefulPrincipalDriver()
        driver.moveDatabase("A")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.activeSheet = .changePassword(user)
            driver.moveDatabase("B")

            await viewModel.load(forceReload: true)

            #expect(viewModel.activeSheet == nil)
        }
    }

    @Test("A review whose staged work the server took away says so and opens nothing")
    func rebaseThatLeavesNothingSaysSo() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: owner)
            driver.dropOnServer(owner)

            await viewModel.requestApply()

            #expect(viewModel.activeSheet == nil)
            #expect(!viewModel.hasChanges)
            #expect(viewModel.actionError?.contains("none of the staged changes") == true)
            #expect(driver.executed.isEmpty)
        }
    }

    @Test("Grants read for an account with nothing staged leave the open review valid")
    func grantsReadAfterTheReviewKeepIt() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()
            #expect(!viewModel.changeManager.hasLoadedGrants(for: owner))

            await viewModel.loadGrants(for: owner)
            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(viewModel.applyFailure == nil)
            #expect(driver.executed.count == 1)
        }
    }

    @Test("A refresh that finds the session in another database clears the work staged in the first")
    func refreshInAnotherDatabaseClearsTheWork() async throws {
        let driver = StatefulPrincipalDriver()
        driver.moveDatabase("A")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            viewModel.selectedScopes = [StatefulPrincipalDriver.table]
            driver.moveDatabase("B")

            await viewModel.load(forceReload: true)

            #expect(!viewModel.hasChanges)
            #expect(!viewModel.canUndo)
            #expect(viewModel.selectedScopes.isEmpty)
            #expect(viewModel.loader?.scope == PrincipalListScope(database: "B"))
            #expect(viewModel.actionError == PrincipalDatabaseMovedError(listed: "A", found: "B").discardedWorkDescription)
        }
    }

    @Test("Until a refresh's list is in, the list on screen keeps reading in its own database")
    func slowRefreshKeepsTheOldPlace() async throws {
        let driver = StatefulPrincipalDriver()
        driver.moveDatabase("A")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            driver.moveDatabase("B")
            let hold = driver.holdNextRead()

            let refresh = Task { await viewModel.load(forceReload: true) }
            await hold.reached.wait()
            #expect(viewModel.loader?.scope == PrincipalListScope(database: "A"))
            #expect(viewModel.changeManager.pendingDrops[owner] != nil)
            await hold.release.open()
            await refresh.value

            #expect(viewModel.changeManager.pendingDrops.isEmpty)
        }
    }

    @Test("A batch that stops part way lists what ran, clears the staged work and Undo, and reads the list again")
    func partWayBatchClearsTheWork() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            await viewModel.requestApply()
            driver.fail(statementsStartingWith: "DROP USER", with: "user V owns objects")
            let reads = driver.listReads

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed == ["ALTER USER U IDENTIFIED BY 's3cret'"])
            #expect(!viewModel.hasChanges)
            #expect(!viewModel.canUndo)
            #expect(viewModel.previewSQL.isEmpty)
            #expect(driver.listReads > reads)
            let report = try #require(viewModel.applyFailure)
            #expect(report.hasPrefix("user V owns objects\n"))
            #expect(report.hasSuffix("Ran:\n\(maskedPassword)\nFailed:\nDROP USER V"))
            #expect(!report.contains("s3cret"))
        }
    }

    @Test("A part-way batch whose list read lands in another database still shows what ran")
    func partWayReportOutlivesTheReviewSheet() async throws {
        let driver = StatefulPrincipalDriver()
        driver.moveDatabase("A")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            await viewModel.requestApply()
            driver.fail(statementsStartingWith: "DROP USER", with: "user V owns objects")
            driver.moveDatabase(afterFailureTo: "B")

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(viewModel.activeSheet == nil)
            let report = try #require(viewModel.actionError)
            #expect(report.hasSuffix("Ran:\n\(maskedPassword)\nFailed:\nDROP USER V"))
        }
    }

    @Test("A statement whose reply the connection lost is reported as one that may have run, and is not staged again")
    func lostReplyMayHaveRun() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()
            driver.fail(statementsStartingWith: "ALTER USER", with: "server closed the connection unexpectedly")

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(!viewModel.hasChanges)
            let report = try #require(viewModel.applyFailure)
            #expect(report.hasSuffix("Failed, and may have run:\n\(maskedPassword)"))
        }
    }

    @Test("No drop starts while a review is read, and no review opens while a drop resolves")
    func dropAndReviewExcludeEachOther() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.isPreparingReview = true
            await viewModel.requestDrop([owner])
            #expect(viewModel.changeManager.pendingDrops.isEmpty)
            #expect(!viewModel.canStartDrop)

            viewModel.isPreparingReview = false
            viewModel.setPassword("s3cret", for: user)
            viewModel.isResolvingDrop = true
            await viewModel.requestApply()
            #expect(viewModel.activeSheet == nil)
        }
    }

    @Test("Work staged after the review was made runs nothing")
    func workStagedAfterTheReviewRunsNothing() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("s3cret", for: user)
            await viewModel.requestApply()

            viewModel.changeManager.stageDrop(owner, options: PluginPrincipalDropOptions())
            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(driver.executed.isEmpty)
            #expect(viewModel.previewSQL.isEmpty)
            #expect(viewModel.hasChanges)
        }
    }
}

@MainActor
struct PrincipalReviewPasswordTests {
    private let user = StatefulPrincipalDriver.user
    private let newcomer = PluginPrincipalRef(name: "N")

    @Test("The review of a create, an alter and a password change holds no typed password")
    func reviewHoldsNoPassword() throws {
        let review = try makeReview([
            .create(PluginPrincipalDefinition(ref: newcomer, password: "s3cret-one")),
            .alter(
                old: PluginPrincipalDefinition(ref: user),
                new: PluginPrincipalDefinition(ref: user, password: "s3cret-two")
            ),
            .setPassword(ref: user, password: "s3cret-three")
        ], on: StatefulPrincipalDriver())

        #expect(review.statements.map(\.sql) == [
            "CREATE USER N IDENTIFIED BY '<password>'",
            "ALTER USER U IDENTIFIED BY '<password>' ACCOUNT LOCK",
            "ALTER USER U IDENTIFIED BY '<password>'"
        ])
        #expect(review.statements.allSatisfy { $0.carriesCredentials })
        #expect(!review.editorScript.text.contains("s3cret"))
    }

    @Test("The confirmation of a drop beside a password change asks without the password the server gets")
    func confirmationHoldsNoPassword() async throws {
        let driver = StatefulPrincipalDriver()
        try await withPrincipals(driver) { _, connection in
            let review = try makeReview([
                .setPassword(ref: user, password: "s3cret"),
                .drop(ref: newcomer, options: PluginPrincipalDropOptions())
            ], on: driver)
            let gate = RequestRecordingGate(allows: true)

            try await DatabaseManager.shared.executePrincipalChanges(
                review, databaseType: .postgresql, connectionId: connection.id, gate: gate
            )

            let asked = await gate.requests
            let request = try #require(asked.first)
            #expect(request.kind == .destructiveQuery)
            #expect(request.sql == "ALTER USER U IDENTIFIED BY '<password>'\nDROP USER N")
            #expect(request.statements.allSatisfy { !$0.contains("s3cret") })
            #expect(driver.executed == ["ALTER USER U IDENTIFIED BY 's3cret'", "DROP USER N"])
        }
    }

    @Test("A server error that quotes the statement is shown without the password")
    func serverErrorHoldsNoPassword() async throws {
        let driver = StatefulPrincipalDriver()
        driver.fail(statementsStartingWith: "ALTER USER", with: "syntax error near 'IDENTIFIED BY 'it''s-s3cret'' at line 1")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("it's-s3cret", for: user)
            await viewModel.requestApply()

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(viewModel.applyFailure == "syntax error near '<password>' at line 1")
            #expect(viewModel.previewSQL == ["ALTER USER U IDENTIFIED BY '<password>'"])
            #expect(driver.executed.isEmpty)
        }
    }

    @Test("A server error cut off inside the password shows none of it")
    func cutServerErrorHoldsNoPassword() async throws {
        let driver = StatefulPrincipalDriver()
        driver.fail(statementsStartingWith: "ALTER USER", with: "syntax error near 'IDENTIFIED BY 'R7!pq")
        try await withPrincipals(driver) { viewModel, _ in
            await viewModel.load()
            viewModel.setPassword("R7!pqZ", for: user)
            await viewModel.requestApply()

            await viewModel.executePendingChanges(gate: AlwaysAllowGate())

            #expect(viewModel.applyFailure == "syntax error near '<password>'")
        }
    }
}

struct PrincipalPasswordMaskTests {
    private func makeMask(_ password: String) throws -> PrincipalPasswordMask {
        let changes = [PrincipalChange.setPassword(ref: StatefulPrincipalDriver.user, password: password)]
        let generator = PrincipalStatementGenerator(driver: StatefulPrincipalDriver())
        return PrincipalPasswordMask(
            changes: changes,
            statements: try generator.generate(changes: changes),
            masked: try generator.maskedStatements(changes: changes)
        )
    }

    @Test("The password goes as typed and as the statement escaped it")
    func masksBothSpellings() throws {
        let mask = try makeMask("pa'ss'word")

        #expect(mask.apply(to: "near 'pa''ss''word'") == "near '<password>'")
        #expect(mask.apply(to: "weak: pa'ss'word.") == "weak: <password>.")
    }

    @Test("A quote the server cut inside the password is masked as well")
    func masksACutQuote() throws {
        let mask = try makeMask("correct-horse-battery-staple")

        #expect(mask.apply(to: "near 'IDENTIFIED BY 'correct-horse-ba' at line 1") == "near 'IDENTIFIED BY '<password>' at line 1")
    }

    @Test("A short password is masked only where it stands alone")
    func shortPasswordLeavesWordsAlone() throws {
        let mask = try makeMask("a")

        #expect(mask.apply(to: "a bad value near 'a'") == "<password> bad value near '<password>'")
    }

    @Test("An error without the password reads as the server wrote it")
    func leavesOtherTextAlone() throws {
        let mask = try makeMask("s3cret-one")

        #expect(mask.apply(to: "permission denied to alter role") == "permission denied to alter role")
    }

    private static let account = PluginPrincipalRef(name: "scott", host: "%")

    @Test("The quotes in an error about a password hold none of its SQL", arguments: [
        ("near 'IDENTIFIED BY 'R7!pq", "near '<password>'"),
        ("near 'IDENTIFIED BY 'aB'c3' at line 1", "near '<password>' at line 1"),
        ("near 'aB''c3!''.", "near '<password>'."),
        ("第1 行附近出现错误: 语法分析出错[R7!pq]附近", "第1 行附近出现错误: 语法分析出错[<password>]附近"),
        ("at or near \"R7\"\nLINE 1: ALTER ROLE scott PASSWORD 'aB'' c3...\n        ^", "at or near \"<password>\""),
        ("LINE 1: ...pqZ' VALID UNTIL", "<password> VALID UNTIL"),
        ("LINE 1: ...A1b2\"cd' CONNECTION LIMIT 1", "<password> CONNECTION LIMIT 1")
    ])
    func redactsQuotes(message: String, expected: String) throws {
        let error = ServerError(pluginErrorMessage: message)
        let password = if message.contains("aB") {
            "aB'c3!"
        } else if message.contains("A1b2") {
            "x9Q-A1b2\"cd"
        } else {
            "R7!pqZ"
        }
        let mask = try makeMask(password)

        #expect(mask.reason(of: error, refusing: Self.account) == expected)
    }

    @Test("The account, its host, an apostrophe, the code and the SQLSTATE stay as the server wrote them")
    func keepsTheServersWording() throws {
        let mask = try makeMask("R7!pqZ")
        let refused = ServerError(
            pluginErrorMessage: "Can't run ALTER USER for 'scott'@'%'", pluginErrorCode: 1_396, pluginSqlState: "HY000"
        )
        let cut = ServerError(pluginErrorMessage: "syntax error near 'R7!", pluginErrorCode: 1_064, pluginSqlState: "42000")

        #expect(mask.reason(of: refused, refusing: Self.account) == refused.localizedDescription)
        #expect(mask.reason(of: cut, refusing: Self.account) == "[1064] syntax error near '<password>' (SQLSTATE: 42000)")
    }

    @Test("An account named in its own password is not told apart from a piece of it")
    func redactsANameInsideThePassword() throws {
        let error = ServerError(pluginErrorMessage: "near 'scott'")

        #expect(try makeMask("scott-tiger").reason(of: error, refusing: Self.account) == "near '<password>'")
    }

    @Test("The placeholder the quote pass puts in is not masked a second time")
    func placeholderIsMaskedOnce() throws {
        let error = ServerError(pluginErrorMessage: "syntax error near 'IDENTIFIED BY 'password123'' at line 1")

        #expect(
            try makeMask("password123").reason(of: error, refusing: Self.account) == "syntax error near '<password>' at line 1"
        )
    }

    @Test("The end of a password cut off on the left is masked before its closing quote, a typed space included")
    func masksACutEnd() throws {
        let error = ServerError(pluginErrorMessage: "LINE 1: ...pqZ ' CONNECTION LIMIT 1")

        #expect(try makeMask("R7!pqZ ").reason(of: error, refusing: Self.account) == "<password> CONNECTION LIMIT 1")
    }

    @Test("SQL the quotes leave uncovered goes from the keyword before the password on", arguments: [
        ("ALTER LOGIN [scott] WITH PASSWORD = N'R7!pq", "ALTER LOGIN [scott] WITH <password>"),
        ("Incorrect syntax near N'R7!pq", "Incorrect syntax near N'<password>'"),
        ("Your password does not satisfy the current policy requirements", "Your password does not satisfy the current policy requirements")
    ])
    func cutsAtTheKeyword(message: String, expected: String) throws {
        let error = ServerError(pluginErrorMessage: message)

        #expect(try makeMask("R7!pqZ").reason(of: error, refusing: PluginPrincipalRef(name: "scott")) == expected)
    }

    @Test("An error about a statement without a password keeps its quotes")
    func leavesOtherStatementsAlone() throws {
        let error = ServerError(pluginErrorMessage: "table 'EMP' does not exist")

        #expect(try makeMask("R7!pqZ").reason(of: error, refusing: nil) == "table 'EMP' does not exist")
    }
}
