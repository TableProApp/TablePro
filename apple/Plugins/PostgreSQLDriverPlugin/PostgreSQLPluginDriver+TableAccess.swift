//
//  PostgreSQLPluginDriver+TableAccess.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

extension PostgreSQLPluginDriver: PluginTableAccess {
    func fetchTableAccess(table: String, schema: String?) async throws -> PluginTableAccessInfo {
        guard let relation = try await accessRelations(table: table, schema: schema).first else {
            return PluginTableAccessInfo(owner: nil, privileges: [])
        }
        return PluginTableAccessInfo(
            owner: relation.owner,
            privileges: PostgreSQLTableAccess.privileges(of: relation, capabilities: versionedCapabilities)
        )
    }

    func fetchTableAccessDDL(table: String, schema: String?) async throws -> PluginTableAccessDDL {
        PostgreSQLTableAccess.statements(
            for: try await accessRelations(table: table, schema: schema),
            capabilities: versionedCapabilities
        )
    }

    private func accessRelations(table: String, schema: String?) async throws -> [PostgreSQLTableAccess.Relation] {
        let query = PostgreSQLTableAccess.query(schema: schema ?? core.currentSchema, table: table)
        let result = try await catalogRead(query)
        return PostgreSQLTableAccess.relations(from: result.rows.map { $0.map(\.asText) })
    }
}
