//
//  PluginDatabaseDriver+ColumnStatements.swift
//  TableProPluginKit
//

import Foundation

public extension PluginDatabaseDriver {
    func generateAddColumnSQL(table: String, schema: String?, column: PluginColumnDefinition) -> String? {
        generateAddColumnSQL(table: table, column: column)
    }

    func generateModifyColumnSQL(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> String? {
        generateModifyColumnSQL(table: table, oldColumn: oldColumn, newColumn: newColumn)
    }

    func generateAddColumnStatements(table: String, schema: String?, column: PluginColumnDefinition) -> [String]? {
        generateAddColumnSQL(table: table, schema: schema, column: column).map { [$0] }
    }

    func generateModifyColumnStatements(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> [String]? {
        generateModifyColumnSQL(table: table, schema: schema, oldColumn: oldColumn, newColumn: newColumn).map { [$0] }
    }
}
