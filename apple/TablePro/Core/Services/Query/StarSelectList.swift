//
//  StarSelectList.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// What a read of every column selects. `*` leaves out a column such as MySQL's INVISIBLE one, so a table with one has
// its columns named. Any other table keeps `*`, which a column added on the server since the list was read cannot break.
enum StarSelectList {
    static func canLeaveColumnsOut(_ databaseType: DatabaseType) -> Bool {
        PluginMetadataRegistry.shared.snapshot(for: databaseType)?.capabilities.leavesColumnsOutOfStar ?? false
    }

    // Nil where `*` returns every column.
    static func names(over columns: [ColumnInfo]) -> [String]? {
        guard columns.contains(where: { $0.isInvisible }) else { return nil }
        return columns.filter(\.isReadable).map(\.name)
    }

    // Nil where `*` returns every column an INSERT may give a value, which a generated one is not.
    static func insertedNames(over columns: [ColumnInfo]) -> [String]? {
        guard columns.contains(where: { $0.isGenerated }) else { return names(over: columns) }
        return columns.filter { $0.isReadable && !$0.isGenerated }.map(\.name)
    }

    static func names(over columns: [PluginColumnInfo]) -> [String]? {
        guard columns.contains(where: { $0.isInvisible == true }) else { return nil }
        return names(over: columns.map(ColumnInfo.init))
    }

    static func names(
        ofTable table: String,
        schema: String?,
        databaseType: DatabaseType,
        driver: DatabaseDriver
    ) async throws -> [String]? {
        guard canLeaveColumnsOut(databaseType) else { return nil }
        return names(over: try await driver.fetchColumns(table: table, schema: schema))
    }
}
