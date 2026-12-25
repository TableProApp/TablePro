// A key the server makes comes back once, in the answer to the request that made it. Save has to show it, and it must
// reach nothing that is kept: not the history, not an error, not a printed value.

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private struct CreateRefused: LocalizedError {
    var errorDescription: String? { "too many keys" }
}

private final class KeyIssuingDriver: PluginDriverStub, PluginPrincipalManagement, @unchecked Sendable {
    let rollsBackPrincipalStatements: Bool
    let returnsIssuedSecrets: Bool
    private let lock = NSLock()
    private var refusedName: String?
    private var database: String? = "A"
    private var databaseAfterCreate: String?

    init(rollsBack: Bool = false, returnsSecrets: Bool = true) {
        rollsBackPrincipalStatements = rollsBack
        returnsIssuedSecrets = returnsSecrets
    }

    var supportsTransactions: Bool { rollsBackPrincipalStatements }
    func sessionTransactionState() async -> PluginSessionTransactionState { .idle }

    static func secret(for name: String) -> String { "s3cret-value-of-\(name)" }

    func refuse(_ name: String) { lock.withLock { refusedName = name } }
    func moveDatabase(afterCreateTo name: String) { lock.withLock { databaseAfterCreate = name } }

    func principalDatabase() async throws -> String? { lock.withLock { database } }

    func execute(query: String) async throws -> PluginQueryResult {
        guard query.hasPrefix("CREATE KEY ") else { return .empty }
        let name = String(query.dropFirst("CREATE KEY ".count))
        try lock.withLock {
            if refusedName == name { throw CreateRefused() }
            if let databaseAfterCreate { database = databaseAfterCreate }
        }
        return PluginQueryResult(
            columns: ["id", "value"],
            columnTypeNames: ["string", "string"],
            rows: [[.text("1"), .text(Self.secret(for: name))]],
            rowsAffected: 1,
            executionTime: 0
        )
    }

    func issuedSecret(of statement: String, columns: [String], rows: [[PluginCellValue]]) -> String? {
        guard statement.hasPrefix("CREATE KEY "), let index = columns.firstIndex(of: "value") else { return nil }
        return rows.first?[index].asText
    }

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] { [] }
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog { PluginPrivilegeCatalog() }
    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] { [] }
    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? {
        ["CREATE KEY \(definition.ref.name)"]
    }
    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? { nil }
    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? { nil }
    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? { nil }
    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { nil }
    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { nil }
}

private actor RecordingHistory: QueryHistoryRecording {
    private(set) var requests: [QueryHistoryRecordRequest] = []

    func record(_ request: QueryHistoryRecordRequest) async -> Bool {
        requests.append(request)
        return true
    }
}

@MainActor
struct IssuedPrincipalSecretTests {
    private func create(
        _ names: [String],
        on driver: KeyIssuingDriver
    ) async throws -> (viewModel: UsersRolesViewModel, history: [QueryHistoryRecordRequest]) {
        let connection = TestFixtures.makeConnection(type: DatabaseType(rawValue: "Typesense"))
        let manager = DatabaseManager()
        let history = RecordingHistory()
        manager.historyRecorder = history
        manager.injectSession(
            ConnectionSession(connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)),
            for: connection.id
        )
        defer { manager.removeSession(for: connection.id) }

        let viewModel = UsersRolesViewModel(
            connectionId: connection.id, databaseType: connection.type, databaseManager: manager
        )
        await viewModel.load()
        for name in names {
            viewModel.createPrincipal(PluginPrincipalDefinition(ref: PluginPrincipalRef(name: name)))
        }
        await viewModel.requestApply()
        try #require(viewModel.isReviewOpen)
        await viewModel.executePendingChanges(gate: AlwaysAllowGate())
        return (viewModel, await history.requests)
    }

    private func shown(_ viewModel: UsersRolesViewModel) -> (secrets: [IssuedPrincipalSecret], failure: String?)? {
        guard case let .issuedSecrets(secrets, failure) = viewModel.activeSheet else { return nil }
        return (secrets, failure)
    }

    @Test("A save that made keys shows each one beside its name, and closes the review")
    func createdKeysAreShown() async throws {
        let (viewModel, _) = try await create(["search", "import"], on: KeyIssuingDriver())

        let sheet = try #require(shown(viewModel))
        #expect(sheet.secrets.map(\.principal.name) == ["search", "import"])
        #expect(sheet.secrets.map(\.value) == [
            KeyIssuingDriver.secret(for: "search"), KeyIssuingDriver.secret(for: "import")
        ])
        #expect(sheet.failure == nil)
        #expect(!viewModel.hasChanges)
    }

    @Test("The history records the request that made the key and nothing of the key")
    func historyHoldsNoKey() async throws {
        let (_, history) = try await create(["search"], on: KeyIssuingDriver())

        #expect(history.map(\.query) == ["CREATE KEY search;"])
        #expect(!history.contains { "\($0)".contains("s3cret") })
    }

    @Test("A key made before the save failed is still shown, with what failed and without the key in that text")
    func partWaySaveShowsTheKeysItMade() async throws {
        let driver = KeyIssuingDriver()
        driver.refuse("import")
        let (viewModel, _) = try await create(["search", "import"], on: driver)

        let sheet = try #require(shown(viewModel))
        #expect(sheet.secrets.map(\.principal.name) == ["search"])
        let failure = try #require(sheet.failure)
        #expect(failure.hasPrefix("too many keys\n"))
        #expect(!failure.contains("s3cret"))
    }

    @Test("A key the rollback took away is not shown")
    func rolledBackKeysAreNotShown() async throws {
        let driver = KeyIssuingDriver(rollsBack: true)
        driver.refuse("import")
        let (viewModel, _) = try await create(["search", "import"], on: driver)

        #expect(viewModel.isReviewOpen)
        #expect(viewModel.applyFailure == "too many keys")
    }

    @Test("A plugin that cannot hand over the key is not asked to make one", arguments: [true, false])
    func olderPluginMakesNoKey(returnsSecrets: Bool) async {
        let connection = TestFixtures.makeConnection(type: DatabaseType(rawValue: "Typesense"))
        let manager = DatabaseManager()
        let driver = KeyIssuingDriver(returnsSecrets: returnsSecrets)
        manager.injectSession(
            ConnectionSession(connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)),
            for: connection.id
        )
        defer { manager.removeSession(for: connection.id) }
        let viewModel = UsersRolesViewModel(
            connectionId: connection.id, databaseType: connection.type, databaseManager: manager
        )
        await viewModel.load()

        #expect(PrincipalCreateDraft(name: "search").isComplete(for: viewModel.capabilities) == returnsSecrets)
    }

    @Test("A list read in another database leaves the keys on screen")
    func movedListKeepsTheKeys() async throws {
        let driver = KeyIssuingDriver()
        driver.moveDatabase(afterCreateTo: "B")
        driver.refuse("import")
        let (viewModel, _) = try await create(["search", "import"], on: driver)
        let loader = try #require(viewModel.loader)
        #expect(loader.scope.database == "B")

        let elsewhere = PrincipalListScope(database: "C")
        await viewModel.commit(
            PrincipalListLoader.Snapshot(
                principals: [], catalog: PluginPrivilegeCatalog(), scope: elsewhere, driver: driver
            ),
            loader: loader,
            databases: [],
            connectedPrincipal: nil
        )

        #expect(shown(viewModel)?.secrets.count == 1)
    }

    @Test("A printed key, or anything that holds one, shows no part of it")
    func printedKeyIsRedacted() {
        let secret = IssuedPrincipalSecret(principal: PluginPrincipalRef(name: "search"), value: "s3cret")
        let error = PrincipalApplyError(
            disposition: .applied, reason: "refused", ran: [], failed: nil, failedMayHaveRun: false, notRun: [],
            issuedSecrets: [secret]
        )
        let sheet = UsersRolesViewModel.ActiveSheet.issuedSecrets([secret], failure: nil)
        var dumped = ""
        dump(secret, to: &dumped)
        dump(error, to: &dumped)

        for text in ["\(secret)", String(reflecting: secret), "\(error)", String(reflecting: error), "\(sheet)", dumped] {
            #expect(!text.contains("s3cret"))
        }
    }
}

@MainActor
struct OneTimeSecretFieldTests {
    @Test("The value on screen keeps its start and hides the rest", arguments: ["k8pX5hD0793d8YQC", "k8pX5"])
    func masked(_ secret: String) {
        #expect(OneTimeSecretField.masked(secret, keeping: 4) == "k8pX" + String(repeating: "\u{2022}", count: 24))
    }
}
