//
//  MainContentCoordinator+JoinBuilder.swift
//  TablePro
//

import Foundation
import TableProPluginKit

@MainActor
extension MainContentCoordinator {
    var canBuildJoinQuery: Bool {
        JoinBuilderEligibility.supportsJoinBuilder(connection.type)
    }

    func openJoinBuilder(database: String?, schema: String?, tables: [String]) {
        guard canBuildJoinQuery else { return }
        activeSheet = .joinBuilder(JoinBuilderLaunchRequest(
            database: database?.nilIfEmpty ?? browseDatabaseName,
            schema: schema,
            tables: tables
        ))
    }

    // One query joins one schema, so only the tables sharing the first one's are seeded.
    func openJoinBuilder(seededWith selection: Set<DatabaseTreeTableRef>) {
        let refs = selection.sorted { $0.table.name.localizedStandardCompare($1.table.name) == .orderedAscending }
        guard let first = refs.first else {
            openJoinBuilder(database: nil, schema: nil, tables: [])
            return
        }
        // By bytes: a server keeps apart two spellings of a database or schema String equates.
        let tables = refs
            .filter {
                CatalogName.same($0.database, first.database)
                    && CatalogName.same($0.qualifyingSchema, first.qualifyingSchema)
            }
            .map(\.table.name)
        openJoinBuilder(database: first.database, schema: first.qualifyingSchema, tables: tables)
    }

    func openJoinQuery(_ sql: String, database: String) {
        activeSheet = nil
        loadQueryIntoEditor(sql, databaseName: database, forceNewTab: true)
    }
}
