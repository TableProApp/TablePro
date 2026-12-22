import Foundation

public protocol PluginPrincipalManagement: AnyObject, Sendable {
    var supportsPrincipalHostScoping: Bool { get }
    var supportsOwnedObjectReassignment: Bool { get }
    var supportsRoleMembership: Bool { get }
    var restrictsGrantBrowsingToCurrentDatabase: Bool { get }
    var supportsGrantableScopeSearch: Bool { get }
    var rollsBackPrincipalStatements: Bool { get }
    // Whether `sessionTransactionState()` answers on this connection, so `.unknown` means the probe failed and the
    // session may hold a transaction.
    var reportsSessionTransactionState: Bool { get }

    func fetchPrincipals() async throws -> [PluginPrincipalInfo]
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog
    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo]
    func fetchGrantableChildren(of scope: PluginPrivilegeScope) async throws -> [PluginPrivilegeScope]
    func searchGrantableScopes(matching query: String, limit: Int) async throws -> [PluginPrivilegeScope]
    func currentPrincipalRef() async throws -> PluginPrincipalRef?
    func principalOwnsObjects(_ principal: PluginPrincipalRef) async throws -> Bool
    // The database or container the session reads and writes principals and grants in, where that decides which ones it
    // finds. Nil where they belong to the server.
    func principalDatabase() async throws -> String?
    // Why the session cannot take principal statements now, read before anything else in the turn that would run them:
    // a setting under which they would wait in a transaction nothing commits. Nil when it can.
    func principalStatementsRefusal() async throws -> String?

    func privilegeCascades(
        from ancestor: PluginPrivilegeScope,
        to descendant: PluginPrivilegeScope
    ) -> Bool

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]?
    func generateAlterPrincipalSQL(
        old: PluginPrincipalDefinition,
        new: PluginPrincipalDefinition
    ) -> [String]?
    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]?
    func generateDropPrincipalSQL(
        principal: PluginPrincipalRef,
        options: PluginPrincipalDropOptions
    ) -> [String]?
    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]?
    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]?
}

public extension PluginPrincipalManagement {
    var supportsPrincipalHostScoping: Bool { false }
    var supportsOwnedObjectReassignment: Bool { false }
    var supportsRoleMembership: Bool { false }
    var restrictsGrantBrowsingToCurrentDatabase: Bool { false }
    var supportsGrantableScopeSearch: Bool { false }
    var rollsBackPrincipalStatements: Bool { false }
    var reportsSessionTransactionState: Bool { true }

    func currentPrincipalRef() async throws -> PluginPrincipalRef? { nil }
    func principalOwnsObjects(_ principal: PluginPrincipalRef) async throws -> Bool { false }
    func principalDatabase() async throws -> String? { nil }
    func principalStatementsRefusal() async throws -> String? { nil }

    func fetchGrantableChildren(
        of scope: PluginPrivilegeScope
    ) async throws -> [PluginPrivilegeScope] { [] }

    func searchGrantableScopes(
        matching query: String,
        limit: Int
    ) async throws -> [PluginPrivilegeScope] { [] }

    func privilegeCascades(
        from ancestor: PluginPrivilegeScope,
        to descendant: PluginPrivilegeScope
    ) -> Bool { false }
}
