import Foundation
import os
import TableProDamengCore
import TableProPluginKit

struct DamengPrincipalState: Sendable {
    var access: DamengDictionaryAccess?
    var roles: Set<String> = []
    var catalog: PluginPrivilegeCatalog?
    // By grantee, as last read: a table revoke grants back the column grants DM takes along with it.
    var held: [String: [DamengGrant]] = [:]
}

// A schema is what this driver lists as a database, so a table's scope is `.table(database: schema, schema: nil, ...)`.
extension DamengPluginDriver: PluginPrincipalManagement {
    private static let builtInAttributeKey = "BUILT_IN"

    var supportsRoleMembership: Bool { true }
    var supportsGrantableScopeSearch: Bool { true }

    // A table privilege covers its columns; a system privilege such as SELECT ANY TABLE has a name of its own.
    func privilegeCascades(
        from ancestor: PluginPrivilegeScope,
        to descendant: PluginPrivilegeScope
    ) -> Bool {
        guard case .table = ancestor, case .column = descendant else { return false }
        return ancestor.contains(descendant)
    }

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] {
        let access = try await principalDictionaryAccess()
        let users = DamengPrincipalQueries.parseUsers(try await principalRows(DamengPrincipalQueries.users(access: access)))
        let roles = DamengPrincipalQueries.parseNames(try await principalRows(DamengPrincipalQueries.roles(access: access)))
        let grants = DamengPrincipalQueries.parseRoleGrants(
            try await principalRows(DamengPrincipalQueries.roleGrants(access: access))
        )
        let roleNames = Set(roles)
        principalState.withLock { $0.roles = roleNames }

        var memberOf: [String: Set<String>] = [:]
        for grant in grants where roleNames.contains(grant.role) {
            memberOf[grant.grantee, default: []].insert(grant.role)
        }

        let userInfos = users.filter { !roleNames.contains($0.name) }.map { user in
            PluginPrincipalInfo(
                ref: PluginPrincipalRef(name: user.name),
                canLogin: !user.isLocked,
                attributes: Self.principalAttributes(user.name),
                memberOf: (memberOf[user.name] ?? []).sorted()
            )
        }
        let roleInfos = roles.map { role in
            PluginPrincipalInfo(
                ref: PluginPrincipalRef(name: role),
                isRole: true,
                canLogin: false,
                attributes: Self.principalAttributes(role),
                memberOf: (memberOf[role] ?? []).sorted()
            )
        }
        return userInfos + roleInfos
    }

    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog {
        if let cached = principalState.withLock({ $0.catalog }) {
            return cached
        }
        let access = try await principalDictionaryAccess()
        let systemPrivileges = DamengPrincipalQueries.parseNames(
            try await principalRows(DamengPrincipalQueries.systemPrivilegeCatalog(access: access))
        ).compactMap(DamengPrivilegeName.sanitized)
        let catalog = PluginPrivilegeCatalog(
            serverPrivileges: systemPrivileges.map {
                Self.privilegeDescriptor($0, category: DamengPrivilegeCategory.of(systemPrivilege: $0))
            },
            tablePrivileges: DamengPrincipalQueries.tablePrivileges.map {
                Self.privilegeDescriptor($0, category: DamengPrivilegeCategory.of(objectPrivilege: $0))
            },
            columnPrivileges: DamengPrincipalQueries.columnPrivileges.map {
                Self.privilegeDescriptor($0, category: DamengPrivilegeCategory.of(objectPrivilege: $0))
            },
            supportsDynamicPrivileges: false
        )
        principalState.withLock { $0.catalog = catalog }
        return catalog
    }

    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] {
        let access = try await principalDictionaryAccess()
        let name = principal.name
        let system = DamengPrincipalQueries.parseSystemPrivileges(
            try await principalRows(DamengPrincipalQueries.systemPrivileges(grantee: name, access: access))
        )
        let objects = DamengPrincipalQueries.objectGrants(
            tableRows: try await principalRows(DamengPrincipalQueries.objectPrivileges(grantee: name, access: access)),
            columnRows: try await principalRows(DamengPrincipalQueries.columnPrivileges(grantee: name, access: access))
        )
        principalState.withLock { $0.held[name] = system + objects }
        return (system + objects).map(Self.pluginGrant)
    }

    func fetchGrantableChildren(of scope: PluginPrivilegeScope) async throws -> [PluginPrivilegeScope] {
        switch scope {
        case let .database(owner):
            return try await principalNames(DamengPrincipalQueries.objects(owner: owner)).map {
                .table(database: owner, schema: nil, table: $0)
            }
        case let .table(owner, _, table):
            return try await principalNames(DamengPrincipalQueries.columns(owner: owner, table: table)).map {
                .column(database: owner, schema: nil, table: table, column: $0)
            }
        case .server, .schema, .column:
            return []
        @unknown default:
            return []
        }
    }

    func searchGrantableScopes(matching query: String, limit: Int) async throws -> [PluginPrivilegeScope] {
        let search = DamengPrincipalQueries.searchObjects(
            matching: query,
            limit: limit,
            excludingOwners: DamengSystemSchemas.listed
        )
        return try await principalRows(search).compactMap { row in
            guard let owner = row[safe: 0] ?? nil, let table = row[safe: 1] ?? nil else { return nil }
            return .table(database: owner, schema: nil, table: table)
        }
    }

    func currentPrincipalRef() async throws -> PluginPrincipalRef? {
        try await principalNames(DamengPrincipalQueries.currentUser).first.map { PluginPrincipalRef(name: $0) }
    }

    // MARK: - Statements

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? {
        principalStatements.create(
            name: definition.ref.name,
            password: definition.password,
            canLogin: definition.canLogin,
            memberOf: definition.memberOf
        )
    }

    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? {
        guard old.ref == new.ref else { return nil }
        return principalStatements.alter(
            name: old.ref.name,
            oldCanLogin: old.canLogin,
            newCanLogin: new.canLogin,
            oldMemberOf: old.memberOf,
            newMemberOf: new.memberOf
        )
    }

    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? {
        principalStatements.setPassword(name: principal.name, password: password)
    }

    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? {
        principalStatements.drop(name: principal.name)
    }

    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        guard let grants = Self.damengGrants(changeSet.grantsToAdd) else { return nil }
        return principalStatements.grantStatements(grants, to: changeSet.principal.name)
    }

    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        guard let grants = Self.damengGrants(changeSet.grantsToRemove) else { return nil }
        let name = changeSet.principal.name
        return principalStatements.revokeStatements(grants, from: name, held: principalState.withLock { $0.held[name] })
    }

    // MARK: - Helpers

    private var principalStatements: DamengPrincipalStatements {
        DamengPrincipalStatements(roles: principalState.withLock { $0.roles })
    }

    // Probed once per connection: an account that cannot read DBA_USERS reads the USER_ and ALL_ views instead.
    private func principalDictionaryAccess() async throws -> DamengDictionaryAccess {
        if let access = principalState.withLock({ $0.access }) {
            return access
        }
        let access: DamengDictionaryAccess
        do {
            _ = try await principalRows(DamengPrincipalQueries.dbaProbe)
            access = .dba
        } catch let error as DamengError
            where DamengPrincipalQueries.isDictionaryAccessDenied(serverCode: error.serverCode) {
            access = .session
        }
        principalState.withLock { $0.access = access }
        return access
    }

    private func principalRows(_ query: DamengPrincipalQuery) async throws -> [[String?]] {
        let result = try await executeWithReconnect(
            query: query.sql, parameters: query.parameters.map { .text($0) }, rowCap: nil, replay: .replayable
        )
        // A grant set read in part would read as the whole: a revoke restores column grants from it.
        guard !result.isTruncated else {
            throw DamengError(message: String(localized: "The Dameng catalog has more rows than can be read at once."))
        }
        return result.rows.map { row in row.map(\.asText) }
    }

    private func principalNames(_ query: DamengPrincipalQuery) async throws -> [String] {
        DamengPrincipalQueries.parseNames(try await principalRows(query))
    }

    // The list's only way to mark a principal: DM gives no attribute a statement could change.
    private static func principalAttributes(_ name: String) -> [PluginPrincipalAttribute] {
        guard DamengBuiltInPrincipals.contains(name) else { return [] }
        return [PluginPrincipalAttribute(key: builtInAttributeKey, label: String(localized: "Built in"), isEnabled: true)]
    }

    private static func privilegeDescriptor(
        _ name: String,
        category: DamengPrivilegeCategory
    ) -> PluginPrivilegeDescriptor {
        let key = switch category {
        case .data: PluginPrivilegeCategoryKey.data
        case .structure: PluginPrivilegeCategoryKey.structure
        case .administration: PluginPrivilegeCategoryKey.administration
        }
        return PluginPrivilegeDescriptor(name: name, label: name, category: key)
    }

    // A scope that carries a schema names the owner there; the tree's own scopes keep it in `database`.
    private static func damengGrants(_ grants: [PluginGrantInfo]) -> [DamengGrant]? {
        var converted: [DamengGrant] = []
        for grant in grants {
            let securable: DamengSecurable
            switch grant.scope {
            case .server:
                securable = .system
            case let .table(database, schema, table), let .column(database, schema, table, _):
                securable = .object(owner: schema ?? database, name: table)
            case .database, .schema:
                return nil
            @unknown default:
                return nil
            }
            converted.append(DamengGrant(
                privilege: grant.privilege,
                securable: securable,
                column: grant.scope.columnName,
                isGrantable: grant.isGrantable
            ))
        }
        return converted
    }

    private static func pluginGrant(_ grant: DamengGrant) -> PluginGrantInfo {
        let scope: PluginPrivilegeScope
        switch grant.securable {
        case .system:
            scope = .server
        case let .object(owner, name):
            scope = grant.column.map {
                .column(database: owner, schema: nil, table: name, column: $0)
            } ?? .table(database: owner, schema: nil, table: name)
        }
        return PluginGrantInfo(privilege: grant.privilege, scope: scope, isGrantable: grant.isGrantable)
    }
}
