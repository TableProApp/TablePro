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

    // Why `generateRevokeSQL(changeSet:)` returns nil for `changeSet`, in words for the person who staged it. Nil where
    // the host's own answer fits.
    func revokeRefusal(changeSet: PluginPrincipalChangeSet) -> String?

    // What `generateRevokeSQL(changeSet:)` reads for `principal` beyond the grants `fetchGrants(for:)` returned, as that
    // call last read it. A review keeps it, and a save whose own read finds other bytes is outdated. Nil where a revoke
    // reads nothing more.
    func revokeBasis(for principal: PluginPrincipalRef) -> Data?

    // Makes a principal together with its first grants, for a server that takes both in one request and never changes them
    // after. Nil where the grants run as statements of their own. Throws when no single request can hold `grants`.
    func generateCreatePrincipalSQL(
        definition: PluginPrincipalDefinition,
        grants: [PluginGrantInfo]
    ) throws -> [String]?

    // Whether `issuedSecret` reads what the server makes for a new principal. A driver built before it says no, and the
    // host then refuses to make one nobody could use.
    var returnsIssuedSecrets: Bool { get }

    // The secret the server made when it ran `statement`, taken from that statement's result, for a server that never
    // gives it out again. The host shows it once and keeps it out of the history and the log. Nil for any other statement.
    func issuedSecret(of statement: String, columns: [String], rows: [[PluginCellValue]]) -> String?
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
    func revokeRefusal(changeSet: PluginPrincipalChangeSet) -> String? { nil }
    func revokeBasis(for principal: PluginPrincipalRef) -> Data? { nil }
    func generateCreatePrincipalSQL(
        definition: PluginPrincipalDefinition,
        grants: [PluginGrantInfo]
    ) throws -> [String]? { nil }
    var returnsIssuedSecrets: Bool { false }
    func issuedSecret(of statement: String, columns: [String], rows: [[PluginCellValue]]) -> String? { nil }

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
