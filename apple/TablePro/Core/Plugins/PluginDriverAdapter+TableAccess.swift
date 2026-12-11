//
//  PluginDriverAdapter+TableAccess.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension PluginDriverAdapter {
    @concurrent
    func fetchStandaloneTableDDL(table: String, schema: String?) async throws -> PluginStandaloneTableDDL? {
        try await pluginDriver.fetchStandaloneTableDDL(table: table, schema: readSchema(schema))
    }

    @concurrent
    func fetchTableAccessDDL(table: String, schema: String?) async throws -> PluginTableAccessDDL? {
        guard let access = pluginDriver as? any PluginTableAccess else { return nil }
        return try await access.fetchTableAccessDDL(table: table, schema: readSchema(schema))
    }

    @concurrent
    func fetchTableAccess(table: String, schema: String?) async throws -> PluginTableAccessInfo? {
        guard let access = pluginDriver as? any PluginTableAccess else { return nil }
        return try await access.fetchTableAccess(table: table, schema: readSchema(schema))
    }
}
