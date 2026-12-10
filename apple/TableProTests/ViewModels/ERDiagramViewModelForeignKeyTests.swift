//
//  ERDiagramViewModelForeignKeyTests.swift
//  TableProTests
//

import CoreGraphics
import Foundation
@testable import TablePro
import Testing

@MainActor
struct ERDiagramViewModelForeignKeyTests {
    private func loadedFixture() async -> ERDiagramLoadFixture {
        let fixture = ERDiagramLoadFixture(tableCount: 1, columnsPerTable: 3)
        fixture.driver.addTable("accounts", columns: [
            TestFixtures.makeColumnInfo(name: "tenant_id", isPrimaryKey: true),
            TestFixtures.makeColumnInfo(name: "id", isPrimaryKey: true),
            TestFixtures.makeColumnInfo(name: "name", dataType: "TEXT", isPrimaryKey: false)
        ])
        await fixture.viewModel.loadDiagram()
        return fixture
    }


    @Test("A drop on a member of a two-column key offers both key columns, the dragged pair in its place")
    func dropOnACompositeKeyOffersBothColumns() async throws {
        let fixture = await loadedFixture()
        defer { fixture.tearDown() }
        let target = ERDiagramColumnHit(
            nodeId: UUID(), tableName: "accounts", columnName: "id", rowRect: .zero, isDropped: false
        )

        let started = fixture.viewModel.foreignKeyDraft(from: "table_0", column: "column_1", to: target)

        #expect(started.referencedTable == "accounts")
        #expect(started.pairs.map { $0.referencedColumn } == ["tenant_id", "id"])
        #expect(started.pairs.last?.column == "column_1")
        #expect(started.foreignKey.referencedColumns == ["tenant_id", "id"])
    }

    // SC-15: the key is staged at once and its References are chosen in the inspector, starting at Choose a Table.
    @Test("Add Foreign Key from a column starts with no referenced table and the column alone")
    func menuStartsAtChooseATable() async throws {
        let fixture = await loadedFixture()
        defer { fixture.tearDown() }

        let started = fixture.viewModel.foreignKeyDraft(from: "table_0", column: "column_2", to: nil)

        #expect(started.referencedTable.isEmpty)
        #expect(started.pairs.map { $0.column } == ["column_2"])
        #expect(started.foreignKey.referencedTable.isEmpty)
        #expect(started.name == fixture.viewModel.defaultForeignKeyName(table: "table_0", column: "column_2"))
    }

    @Test("A table with a single-column key still starts with one pair")
    func singleKeyIsOnePair() async throws {
        let fixture = await loadedFixture()
        defer { fixture.tearDown() }
        let target = ERDiagramColumnHit(
            nodeId: UUID(), tableName: "table_0", columnName: "column_0", rowRect: .zero, isDropped: false
        )

        let started = fixture.viewModel.foreignKeyDraft(from: "accounts", column: "name", to: target)

        #expect(started.pairs.map { $0.column } == ["name"])
        #expect(started.pairs.map { $0.referencedColumn } == ["column_0"])
    }
}
