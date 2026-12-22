import Foundation
import TableProPluginKit

// The reads made for one list of users and roles. Each one that depends on where the session is runs in a turn that
// first checks the session is still where the list was read: grants, objects or owners read elsewhere are not its own.
struct PrincipalListLoader: Sendable {
    struct Snapshot: Sendable {
        let principals: [PluginPrincipalInfo]
        let catalog: PluginPrivilegeCatalog
        let scope: PrincipalListScope
        // The turn can reconnect before it reads, so the reads after it go through the driver it read with.
        let driver: any PluginDatabaseDriver & PluginPrincipalManagement
    }

    let connectionId: UUID
    let scope: PrincipalListScope
    private let driver: any PluginDatabaseDriver & PluginPrincipalManagement
    private let databaseManager: DatabaseManager

    init(
        connectionId: UUID,
        scope: PrincipalListScope,
        driver: any PluginDatabaseDriver & PluginPrincipalManagement,
        databaseManager: DatabaseManager
    ) {
        self.connectionId = connectionId
        self.scope = scope
        self.driver = driver
        self.databaseManager = databaseManager
    }

    static func load(connectionId: UUID, databaseManager: DatabaseManager) async throws -> Snapshot {
        try await databaseManager.readPrincipalList(connectionId: connectionId)
    }

    func databases() async throws -> [String] {
        try await driver.fetchDatabases()
    }

    func currentPrincipal() async throws -> PluginPrincipalRef? {
        try await driver.currentPrincipalRef()
    }

    func grants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] {
        try await read { try await $0.fetchGrants(for: principal) }
    }

    func grantableChildren(of scope: PluginPrivilegeScope) async throws -> [PluginPrivilegeScope] {
        try await read { try await $0.fetchGrantableChildren(of: scope) }
    }

    func searchScopes(matching query: String, limit: Int) async throws -> [PluginPrivilegeScope] {
        try await read { try await $0.searchGrantableScopes(matching: query, limit: limit) }
    }

    func ownsObjects(_ principal: PluginPrincipalRef) async throws -> Bool {
        try await read { try await $0.principalOwnsObjects(principal) }
    }

    private func read<T: Sendable>(
        _ body: @MainActor @Sendable @escaping (any PluginDatabaseDriver & PluginPrincipalManagement) async throws -> T
    ) async throws -> T {
        try await databaseManager.readForPrincipalList(in: scope, connectionId: connectionId, body)
    }
}
