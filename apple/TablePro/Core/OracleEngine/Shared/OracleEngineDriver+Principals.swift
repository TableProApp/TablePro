import Foundation
import os
import TableProFFI
import TableProPluginKit

// A schema is what this driver lists as a database, so a table's scope is `.table(database: owner, schema: nil)`.
nonisolated extension OracleEngineDriver: PluginPrincipalManagement {
    var supportsRoleMembership: Bool { true }
    var supportsGrantableScopeSearch: Bool { true }

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] {
        let principals = try await call { try await $0.principals(cancel: $1) }
        let roles = Set(principals.filter(\.principal.isRole).map(\.principal.name))
        state.withLockUnchecked { $0.roles = roles }
        return principals.map { principal in
            PluginPrincipalInfo(
                ref: PluginPrincipalRef(name: principal.principal.name),
                isRole: principal.principal.isRole,
                canLogin: principal.canLogin,
                memberOf: principal.memberOf.map(\.role)
            )
        }
    }

    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog {
        if let catalog = state.withLockUnchecked({ $0.privilegeCatalog }) { return catalog }
        let catalog = OracleEnginePrincipals.catalog(try await call { try await $0.privilegeCatalog(cancel: $1) })
        state.withLockUnchecked { $0.privilegeCatalog = catalog }
        return catalog
    }

    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] {
        let principal = engineRef(principal)
        return try await call { try await $0.grants(principal: principal, cancel: $1) }.map(OracleEnginePrincipals.grant)
    }

    // The GRANT statements an export writes for one principal.
    func grantStatements(for principal: PluginPrincipalRef) async throws -> [String] {
        let principal = engineRef(principal)
        return try await call { try await $0.grantStatements(of: .principal(principal: principal), cancel: $1) }
    }

    func fetchGrantableChildren(of scope: PluginPrivilegeScope) async throws -> [PluginPrivilegeScope] {
        guard let scope = OracleEnginePrincipals.scope(scope) else { return [] }
        return try await call { try await $0.grantableChildren(scope: scope, cancel: $1) }
            .map(OracleEnginePrincipals.scope)
    }

    func searchGrantableScopes(matching query: String, limit: Int) async throws -> [PluginPrivilegeScope] {
        try await call {
            try await $0.searchGrantableScopes(text: query, limit: UInt32(clamping: limit), cancel: $1)
        }.map(OracleEnginePrincipals.scope)
    }

    func currentPrincipalRef() async throws -> PluginPrincipalRef? {
        try await call { try await $0.currentPrincipal(cancel: $1) }.map { PluginPrincipalRef(name: $0.name) }
    }

    func principalDatabase() async throws -> String? {
        try OracleEnginePrincipals.database(try await call { try await $0.principalDatabase(cancel: $1) })
    }

    func privilegeCascades(from ancestor: PluginPrivilegeScope, to descendant: PluginPrivilegeScope) -> Bool {
        guard let from = OracleEnginePrincipals.scope(ancestor), let to = OracleEnginePrincipals.scope(descendant) else {
            return false
        }
        return engine?.privilegeCascades(from: from, to: to) ?? false
    }

    // MARK: - Statements

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? {
        statements(.create(
            principal: EnginePrincipalRef(name: definition.ref.name, isRole: !definition.canLogin),
            password: definition.password,
            memberOf: OracleEnginePrincipals.memberships(definition.memberOf)
        ))
    }

    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? {
        guard old.ref == new.ref else { return nil }
        return statements(.alter(from: enginePrincipal(old), to: enginePrincipal(new)))
    }

    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? {
        statements(.setPassword(principal: engineRef(principal), password: password))
    }

    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? {
        statements(.drop(principal: engineRef(principal)))
    }

    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        guard let grants = OracleEnginePrincipals.grants(changeSet.grantsToAdd) else { return nil }
        return statements(.grant(grants: grants, to: engineRef(changeSet.principal)))
    }

    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        guard let grants = OracleEnginePrincipals.grants(changeSet.grantsToRemove) else { return nil }
        return statements(.revoke(grants: grants, from: engineRef(changeSet.principal)))
    }

    func grantRefusal(changeSet: PluginPrincipalChangeSet) -> String? {
        guard let grants = OracleEnginePrincipals.grants(changeSet.grantsToAdd) else { return nil }
        let plan = try? engine?.planPrincipalChange(change: .grant(grants: grants, to: engineRef(changeSet.principal)))
        return plan?.refusal.flatMap(OracleEnginePrincipals.sentence)
    }

    // An empty list means nothing changed. Nil means it can't be written.
    private func statements(_ change: EnginePrincipalChange) -> [String]? {
        guard let plan = try? engine?.planPrincipalChange(change: change), plan.refusal == nil else { return nil }
        return plan.statements.map(\.sql)
    }

    private func engineRef(_ ref: PluginPrincipalRef) -> EnginePrincipalRef {
        EnginePrincipalRef(name: ref.name, isRole: state.withLockUnchecked { $0.roles.contains(ref.name) })
    }

    private func enginePrincipal(_ definition: PluginPrincipalDefinition) -> EnginePrincipal {
        EnginePrincipal(
            principal: engineRef(definition.ref),
            canLogin: definition.canLogin,
            memberOf: OracleEnginePrincipals.memberships(definition.memberOf)
        )
    }
}

nonisolated enum OracleEnginePrincipals {
    // The lists come from the catalog's session and the changes run on the person's own, which ALTER SESSION SET
    // CONTAINER moves alone.
    static func database(_ database: EnginePrincipalDatabase) throws -> String? {
        guard let listed = database.listed, let changed = database.changed, listed != changed else {
            return database.listed
        }
        throw OracleEngineError(.containersDiffer(listed: listed, editor: changed))
    }

    static func sentence(for refusal: EnginePrincipalRefusal) -> String? {
        switch (refusal.code, refusal.subject) {
        case ("principal.role_privilege", let privilege?):
            String(format: String(localized: "Oracle doesn't grant %@ to a role. Grant it to each user instead."), privilege)
        case ("principal.role_grant_option", let privilege?):
            String(format: String(localized: """
                Oracle doesn't let a role pass %@ on to others. Grant it to the role without the grant option, or to a \
                user with it.
                """), privilege)
        default:
            nil
        }
    }

    static func catalog(_ catalog: EnginePrivilegeCatalog) -> PluginPrivilegeCatalog {
        PluginPrivilegeCatalog(
            serverPrivileges: catalog.server.map(descriptor),
            tablePrivileges: catalog.table.map(descriptor),
            columnPrivileges: catalog.column.map(descriptor),
            supportsDynamicPrivileges: false
        )
    }

    private static func descriptor(_ privilege: EnginePrivilege) -> PluginPrivilegeDescriptor {
        let category = switch privilege.category {
        case .data: PluginPrivilegeCategoryKey.data
        case .structure: PluginPrivilegeCategoryKey.structure
        case .administration: PluginPrivilegeCategoryKey.administration
        }
        return PluginPrivilegeDescriptor(name: privilege.name, label: privilege.name, category: category)
    }

    // The host can't show whether a membership has the admin option, and one that is the same on both sides is left alone.
    static func memberships(_ roles: [String]) -> [EngineRoleMembership] {
        roles.map { EngineRoleMembership(role: $0, adminOption: false) }
    }

    static func grant(_ grant: EngineGrant) -> PluginGrantInfo {
        PluginGrantInfo(privilege: grant.privilege, scope: scope(grant.scope), isGrantable: grant.grantable)
    }

    // Oracle grants nothing on a schema, so one such grant leaves the whole change unwritten.
    static func grants(_ grants: [PluginGrantInfo]) -> [EngineGrant]? {
        var converted: [EngineGrant] = []
        for grant in grants {
            guard let scope = scope(grant.scope) else { return nil }
            if case .schema = scope { return nil }
            converted.append(EngineGrant(privilege: grant.privilege, scope: scope, grantable: grant.isGrantable))
        }
        return converted
    }

    static func scope(_ scope: PluginPrivilegeScope) -> EnginePrivilegeScope? {
        switch scope {
        case .server:
            return .server
        case .database(let owner):
            return .schema(name: owner)
        case .table(let owner, _, let table):
            return .table(name: TableName(schema: owner, name: table))
        case .column(let owner, _, let table, let column):
            return .column(of: TableName(schema: owner, name: table), name: column)
        case .schema:
            return nil
        @unknown default:
            return nil
        }
    }

    static func scope(_ scope: EnginePrivilegeScope) -> PluginPrivilegeScope {
        switch scope {
        case .server:
            return .server
        case .schema(let owner):
            return .database(owner)
        case .table(let table):
            return .table(database: table.schema ?? "", schema: nil, table: table.name)
        case .column(let table, let column):
            return .column(database: table.schema ?? "", schema: nil, table: table.name, column: column)
        }
    }
}
