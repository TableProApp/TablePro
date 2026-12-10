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

    // The column-batch sink (#4523) builds the same store the row-append path does, so a driver that writes cells into
    // the sink shows byte-identical values. Fills a store through `StoredResultSink` and compares it with `make`.
    @Test func aSinkBuildsAStoreEqualToTheRowAppendPath() throws {
        let columns = ["id", "note"]
        let typeNames = ["int", "text"]
        let rows: [[PluginCellValue]] = [
            [.text("1"), .text("first")],
            [.text("2"), .null],
            [.text("3"), .bytes(Data([0xca, 0xfe]))]
        ]

        let sink = StoredResultSink(rowCap: nil)
        sink.begin(columns: columns, columnTypeNames: typeNames, columnKinds: nil)
        for row in rows {
            for (column, cell) in row.enumerated() { sink.append(cell: cell, column: column) }
            _ = sink.endRow()
        }
        _ = sink.endBatch()
        let sunk = try #require(sink.stored)
        sunk.finish(totalRows: UInt64(rows.count), cut: false)

        let made = StoredResult.make(columns: columns, columnTypeNames: typeNames, rows: rows, totalRows: UInt64(rows.count), cut: false)

        #expect(try cells(of: sunk) == cells(of: made))
        #expect(sunk.columns.map { $0.name } == made.columns.map { $0.name })
        #expect(sunk.columns.map { $0.typeName } == made.columns.map { $0.typeName })
    }

    // Drivers write raw server bytes through `appendText`; the frozen path decodes them to a Swift String first. For
    // invalid UTF-8 both must store the same text, or a sink read would show a different value. Proves the core's lossy
    // decode matches `String(decoding:as:UTF8.self)`, so PostgreSQL and SQLite can write raw bytes with no guard.
    @Test func rawInvalidUTF8MatchesTheSwiftDecodedText() throws {
        let invalid: [UInt8] = [0x61, 0xC3, 0x28, 0x62, 0xE2, 0x82, 0x61]
        let swiftText = String(decoding: invalid, as: UTF8.self)

        let sink = StoredResultSink(rowCap: nil)
        sink.begin(columns: ["a"], columnTypeNames: ["t"], columnKinds: nil)
        invalid.withUnsafeBytes { sink.appendText(column: 0, $0) }
        _ = sink.endRow()
        _ = sink.endBatch()
        let sunk = try #require(sink.stored)
        sunk.finish(totalRows: 1, cut: false)

        let made = StoredResult.make(columns: ["a"], columnTypeNames: ["t"], rows: [[.text(swiftText)]], totalRows: 1, cut: false)
        #expect(try cells(of: sunk) == cells(of: made))
    }

    private func cells(of stored: StoredResult) throws -> [[String?]] {
        let reader = try #require(stored.makeReader())
        let window = try #require(
            reader.window(firstRow: 0, rowCount: 100, firstColumn: 0, columnCount: 100, maxCharacters: 1000)
        )
        return (0..<window.rowCount).map { row in
            (0..<window.columnCount).map { column in window.text(row: row, column: column) }
        }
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
