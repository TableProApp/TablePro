//
//  RowChangeStatementFactoryRoundedKeyTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct RowChangeStatementFactoryRoundedKeyTests {
    private let rounded: PluginCellValue = "≈9007199254740992"

    private func factory(primaryKeyColumns: [String] = ["tenant", "id"]) -> RowChangeStatementFactory {
        RowChangeStatementFactory(
            tableName: "big",
            schemaName: nil,
            columns: ["tenant", "id", "n"],
            primaryKeyColumns: primaryKeyColumns,
            generatedColumns: [],
            rowMatchPolicy: .none,
            columnTypeNames: ["tenant": "TEXT", "id": "INTEGER", "n": "INTEGER"],
            databaseType: .cloudflareD1,
            pluginDriver: WindowingDriverStub()
        )
    }

    private func change(_ type: ChangeType, row: [PluginCellValue], n: PluginCellValue = "2") -> RowChange {
        let cells = type == .delete ? [] : [CellChange(columnIndex: 2, columnName: "n", oldValue: row[2], newValue: n)]
        return RowChange(rowID: .existing(0), type: type, cellChanges: cells, originalRow: row)
    }

    private func refusal(
        _ change: RowChange,
        primaryKeyColumns: [String] = ["tenant", "id"],
        insertedRowData: [RowID: [PluginCellValue]] = [:]
    ) -> String? {
        let error = #expect(throws: DataWriteError.self) {
            try factory(primaryKeyColumns: primaryKeyColumns).rowWriteStatements(
                for: [change],
                insertedRowData: insertedRowData,
                deletedRowIDs: change.type == .delete ? [change.rowID] : [],
                insertedRowIDs: change.type == .insert ? [change.rowID] : []
            )
        }
        return error?.errorDescription
    }

    @Test("A row with a rounded number in any part of its key is neither changed nor deleted", arguments: [ChangeType.update, .delete])
    func roundedKeyIsRefused(type: ChangeType) {
        let edited = change(type, row: ["a", rounded, "1"])

        #expect(refusal(edited)?.contains(RoundedNumberText.refusal(column: "id")) == true)
        #expect(refusal(edited, primaryKeyColumns: [])?.contains(RoundedNumberText.refusal(column: "id")) == true)
    }

    @Test("A rounded number is not written back as text")
    func roundedValueIsNotWritten() {
        #expect(refusal(change(.update, row: ["a", "1", "1"], n: rounded))?.contains(RoundedNumberText.refusal(column: "n")) == true)

        let copied = RowChange(rowID: .existing(0), type: .insert, cellChanges: [])
        #expect(refusal(copied, insertedRowData: [.existing(0): ["a", "1", rounded]])?.contains(RoundedNumberText.refusal(column: "n")) == true)
    }

    @Test("A text key that starts with ≈, a large key with every digit and a rounded number outside the key are fine")
    func otherRowsAreWritten() throws {
        for row: [PluginCellValue] in [[rounded, "1", "1"], ["≈5", "9007199254740993", "1"], ["a", "1", rounded]] {
            _ = try factory().rowWriteStatements(for: [change(.update, row: row)])
            _ = try factory().rowWriteStatements(for: [change(.delete, row: row)], deletedRowIDs: [.existing(0)])
        }
    }
}
