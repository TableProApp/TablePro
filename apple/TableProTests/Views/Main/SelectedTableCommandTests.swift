//
//  SelectedTableCommandTests.swift
//  TableProTests
//

import Foundation
import SwiftUI
@testable import TablePro
import TableProPluginKit
import Testing

// A table can be selected without being open or in the browsed database, so a command takes the whole reference.
@MainActor
struct SelectedTableCommandTests {
    @Test("Maintenance runs in the selected table's own database and schema")
    func maintenanceNamesTheSelectedDatabase() throws {
        let connection = TestFixtures.makeConnection(database: "db1", type: .mysql)
        let coordinator = SessionStateFactory.create(connection: connection, payload: nil).coordinator
        defer { coordinator.teardown() }
        let ref = DatabaseTreeTableRef(
            database: "db2",
            schema: "sales",
            table: TableInfo(name: "customers", type: .table, rowCount: nil, schema: nil)
        )
        let actions = MainContentCommandActions(
            coordinator: coordinator,
            connection: connection,
            selectedTables: .constant([ref]),
            pendingTruncates: .constant([]),
            pendingDeletes: .constant([]),
            tableOperationOptions: .constant([:]),
            trailingPaneState: TrailingPaneState()
        )

        actions.runMaintenanceOperation(
            PluginMaintenanceOperation(name: "OPTIMIZE TABLE", appliesTo: [.table], scope: .object)
        )

        guard case .maintenance(_, let table, let database, let schema, let isTemporary) = try #require(coordinator.activeSheet) else {
            Issue.record("Maintenance must present its sheet")
            return
        }
        #expect(table == "customers")
        #expect(database == "db2")
        #expect(schema == "sales")
        #expect(!isTemporary)
    }
}
