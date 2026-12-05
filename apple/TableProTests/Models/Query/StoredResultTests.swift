//
//  StoredResultTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

// Fills the core store from plugin rows and reads it back both ways: a cold per-cell read and a windowed read. The
// macOS result path of ADR 0063; untyped columns return each driver value verbatim.
struct StoredResultTests {
    private func filled() -> StoredResult {
        StoredResult.make(
            columns: ["id", "note"],
            columnTypeNames: ["int", "text"],
            rows: [
                [PluginCellValue.text("1"), .text("first")],
                [.text("2"), .null],
                [.text("3"), .bytes(Data([0xca, 0xfe]))]
            ],
            totalRows: 3,
            cut: false
        )
    }

    @Test func rowCountColumnsAndFinish() {
        let stored = filled()
        #expect(stored.rowCount == 3)
        #expect(stored.isFinished)
        #expect(stored.columnCount == 2)
        #expect(stored.columns.map(\.name) == ["id", "note"])
        #expect(stored.columns.map(\.typeName) == ["int", "text"])
    }

    @Test func coldCellReadsReturnVerbatimTextAndNil() {
        let stored = filled()
        #expect(stored.cellText(row: 0, column: 0) == "1")
        #expect(stored.cellText(row: 0, column: 1) == "first")
        #expect(stored.cellText(row: 1, column: 1) == nil)
        #expect(stored.cellText(row: 99, column: 0) == nil)
        #expect(stored.cellText(row: 0, column: 9) == nil)
    }

    @Test func aWindowReadsBackTheCells() throws {
        let stored = filled()
        let reader = try #require(stored.makeReader())
        let window = try #require(
            reader.window(firstRow: 0, rowCount: 50, firstColumn: 0, columnCount: 10, maxCharacters: 100)
        )
        #expect(window.rowCount == 3)
        #expect(window.columnCount == 2)
        #expect(window.isFinished)
        #expect(window.text(row: 0, column: 0) == "1")
        #expect(window.text(row: 0, column: 1) == "first")
        #expect(window.isNull(row: 1, column: 1))
        #expect(window.text(row: 1, column: 1) == nil)
        #expect(window.text(row: 2, column: 1) == "0xcafe")
    }

    @Test func buildsIncrementallyAndSealsOnFinish() throws {
        let stored = StoredResult.building(columns: ["id", "note"], columnTypeNames: ["int", "text"])
        #expect(stored.rowCount == 0)
        #expect(!stored.isFinished)

        stored.append([[PluginCellValue.text("1"), .text("a")]])
        #expect(stored.rowCount == 1)
        stored.append([[PluginCellValue.text("2"), .null], [.text("3"), .text("c")]])
        #expect(stored.rowCount == 3)
        #expect(!stored.isFinished)

        stored.finish(totalRows: 3, cut: false)
        #expect(stored.isFinished)
        // Sealed: a later append cannot grow the count.
        stored.append([[PluginCellValue.text("4"), .text("d")]])
        #expect(stored.rowCount == 3)

        let reader = try #require(stored.makeReader())
        let window = try #require(
            reader.window(firstRow: 0, rowCount: 10, firstColumn: 0, columnCount: 10, maxCharacters: 100)
        )
        #expect(window.rowCount == 3)
        #expect(window.text(row: 0, column: 0) == "1")
        #expect(window.isNull(row: 1, column: 1))
        #expect(window.text(row: 2, column: 1) == "c")
    }
}
