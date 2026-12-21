//
//  MySQLPluginDriver+SessionScope.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProPluginKit

internal extension MySQLPluginDriver {
    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        try await exportCatalog.openSessionScope(for: purpose, hooks: sessionHooks)
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        try await exportCatalog.closeSessionScope(scope, hooks: sessionHooks)
    }

    func fetchViewDefinitionForExport(view: String, schema: String?) async throws -> String {
        guard flavor.hasMySQLObjectCatalogs else { return try await fetchViewDefinition(view: view, schema: schema) }
        guard let ddl = try await exportCatalog.viewDefinitionForExport(view: view, schema: schema, hooks: sessionHooks) else {
            throw MariaDBPluginError(code: 0, message: "Failed to fetch definition for view '\(view)'", sqlState: nil)
        }
        return ddl
    }

    private var sessionHooks: MySQLExportCatalog.SessionHooks {
        MySQLExportCatalog.SessionHooks(
            runSetup: { [self] in try await self.executeSetup($0) },
            transactionState: { [self] in await self.sessionTransactionState() },
            adjustFootprint: { [self] change in self.adjustFootprint(change) }
        )
    }
}
