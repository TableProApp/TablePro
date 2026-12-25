//
//  ChangeReviewFailureTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProPluginKit
import Testing

// The grid's Review Changes: what it hands the sheet, with its rows and when Save's statements can't be built.
@MainActor
struct ChangeReviewFailureTests {
    private static func staged(_ name: String, in database: String) -> DatabaseTreeTableRef {
        DatabaseTreeTableRef(database: database, schema: nil, table: TestFixtures.makeTableInfo(name: name))
    }

    @Test("A failed build shows its reason and lists no statement")
    func failedBuildListsNoStatement() {
        let fixture = CoordinatorFixture()
        let coordinator = fixture.coordinator
        coordinator.toolbarState.previewStatements = ["DELETE FROM orders;"]
        coordinator.toolbarState.previewChanges = ChangeReview(statements: ["DELETE FROM orders;"], items: [], sections: [])

        coordinator.generatePreviewSQL(
            pendingTruncates: [],
            pendingDeletes: [Self.staged("orders", in: "shop"), Self.staged("events", in: "logs")],
            tableOperationOptions: [:]
        )

        #expect(coordinator.activeSheet?.id == ActiveSheet.sqlPreview.id)
        #expect(coordinator.toolbarState.previewStatements.isEmpty)
        #expect(coordinator.toolbarState.previewChanges == nil)
        #expect(coordinator.toolbarState.previewFailure == DatabaseError.writeSpansDatabases.localizedDescription)
    }

    @Test("The next review drops the last one's failure")
    func nextReviewClearsTheFailure() {
        let fixture = CoordinatorFixture()
        fixture.coordinator.presentChangeReview([], failure: "Refused")
        fixture.coordinator.presentChangeReview(["DROP TABLE orders;"])

        #expect(fixture.coordinator.toolbarState.previewStatements == ["DROP TABLE orders;"])
        #expect(fixture.coordinator.toolbarState.previewFailure == nil)
    }

    private static func gridFixture() -> CoordinatorFixture {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(database: "shop", type: .mysql))
        var tab = QueryTab(title: "orders", query: "SELECT * FROM orders", tabType: .table, tableName: "orders")
        tab.execution.lastExecutedAt = Date()
        fixture.addTab(tab, rows: TableRows.from(
            queryRows: [["1", "new"], ["2", "new"]],
            columns: ["id", "state"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)],
            hasAuthoritativeSchema: true
        ))
        fixture.changeManager.configureForTable(
            tableName: "orders", columns: ["id", "state"], primaryKeyColumns: ["id"],
            databaseType: .mysql, generatedColumns: []
        )
        return fixture
    }

    @Test("Staged rows are reviewed with the statements of the plan Save builds")
    func stagedRowsMatchTheSave() throws {
        let fixture = Self.gridFixture()
        let coordinator = fixture.coordinator
        fixture.changeManager.recordRowDeletion(rowID: .existing(1), originalRow: ["2", "new"])
        fixture.changeManager.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "state",
            oldValue: "new", newValue: "paid", originalRow: ["1", "new"]
        )

        coordinator.generatePreviewSQL(pendingTruncates: [], pendingDeletes: [], tableOperationOptions: [:])
        let plan = try coordinator.buildDataWritePlan(pendingTruncates: [], pendingDeletes: [], tableOperationOptions: [:])

        let review = try #require(coordinator.toolbarState.previewChanges)
        #expect(coordinator.toolbarState.previewStatements == plan.displayStatements)
        #expect(review.statements == plan.displayStatements)
        #expect(review.items.compactMap { $0.row?.kind } == [.delete, .update])
        #expect(review.items.map { review.statements(of: $0) } == plan.stepDisplayStatements)
    }

    @Test("Staged rows whose statements can't be built are not listed")
    func failedRowsAreNotListed() {
        let fixture = Self.gridFixture()
        let coordinator = fixture.coordinator
        fixture.changeManager.pluginDriver = RowWriteStubDriver { _, _, _, _ in
            throw PluginRowWriteRefusal(rowIndex: 0, reason: "Refused")
        }
        fixture.changeManager.recordRowDeletion(rowID: .existing(0), originalRow: ["1", "new"])

        coordinator.generatePreviewSQL(pendingTruncates: [], pendingDeletes: [], tableOperationOptions: [:])

        #expect(coordinator.toolbarState.previewStatements.isEmpty)
        #expect(coordinator.toolbarState.previewChanges == nil)
        #expect(coordinator.toolbarState.previewFailure?.contains("Refused") == true)
    }

    @Test("The next review drops the last one's rows")
    func nextReviewClearsTheRows() {
        let fixture = Self.gridFixture()
        fixture.changeManager.recordRowDeletion(rowID: .existing(0), originalRow: ["1", "new"])
        fixture.coordinator.generatePreviewSQL(pendingTruncates: [], pendingDeletes: [], tableOperationOptions: [:])
        #expect(fixture.coordinator.toolbarState.previewChanges != nil)

        fixture.coordinator.presentChangeReview(["ALTER TABLE orders ADD note text;"])

        #expect(fixture.coordinator.toolbarState.previewChanges == nil)
    }

    @Test("The sheet lists rows only for a review that has them", arguments: [true, false])
    func sheetListsRowsOnlyWithRows(holdsRows: Bool) async throws {
        let fixture = Self.gridFixture()
        fixture.changeManager.recordRowDeletion(rowID: .existing(0), originalRow: ["1", "new"])
        fixture.coordinator.generatePreviewSQL(pendingTruncates: [], pendingDeletes: [], tableOperationOptions: [:])
        let state = fixture.coordinator.toolbarState
        if !holdsRows { state.previewChanges = nil }

        let sheet = SQLReviewSheet.changeReview(
            isPresented: .constant(true),
            state: state,
            save: SQLReviewSheet.PrimaryAction(title: "Save Changes", isDestructive: false, work: .immediate {})
        )
        let window = try await HostedAccessibility.host(
            sheet,
            showing: holdsRows ? "change-review-list" : "sql-review-execute",
            size: NSSize(width: 800, height: 560)
        )
        defer { window.orderOut(nil) }

        #expect((HostedAccessibility.element("change-review-list", in: window) != nil) == holdsRows)
    }
}
