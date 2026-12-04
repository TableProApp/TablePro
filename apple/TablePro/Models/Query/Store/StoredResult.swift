//
//  StoredResult.swift
//  TablePro
//

import Foundation
import TableProFFI
import TableProPluginKit

// The rows of one macOS result, held in the core's columnar store (ADR 0063) in place of a Swift row buffer. Built off
// the main actor from the plugin's frozen `[[PluginCellValue]]`, read one cell at a time for cold paths and a window at
// a time for the grid. The store is an immutable Arc once filled and every call here is a read, so sharing it across
// threads is safe; a windowed read opens its own `StoredResultReader`, which is not.
final class StoredResult: @unchecked Sendable {
    let set: TableProFFI.ResultSet
    let columnCount: Int

    init(set: TableProFFI.ResultSet) {
        self.set = set
        self.columnCount = set.columns().count
    }

    // The rows the store holds now; it may still be filling. Clamped to Int for a 64-bit host.
    var rowCount: Int { Int(clamping: set.rowCount()) }

    // self. so the parser does not read a leading `set` in the getter body as a setter accessor.
    var isFinished: Bool { self.set.isFinished() }

    var columns: [ResultColumnInfo] { self.set.columns() }

    // One cell's whole text, nil for SQL NULL. Thread-safe, for a cold reader that wants a single value, not a window.
    func cellText(row: Int, column: Int) -> String? {
        guard row >= 0, column >= 0, column < columnCount else { return nil }
        return (try? set.cellText(row: UInt64(row), column: UInt32(column))) ?? nil
    }

    // The text a value filter on the cell's column reads back as the stored value, nil where none binds again.
    func filterText(row: Int, column: Int) -> String? {
        guard row >= 0, column >= 0, column < columnCount else { return nil }
        return (try? set.filterText(row: UInt64(row), column: UInt32(column))) ?? nil
    }

    // A reader for windowed grid reads. It belongs to one thread; a second reader on another thread opens its own.
    func makeReader() -> StoredResultReader? { StoredResultReader(set) }

    // Rows fed to the host builder in one append, so the boundary copy holds one batch at a time.
    static let fillBatchRows = 4_096

    // Fills a store off the caller from the plugin's rows. `columns`/`columnTypeNames` describe the result; `cut` is
    // the driver's truncation flag. Column types stay untyped text until the plugin adopts the column sink (#4523), so
    // the store returns each driver value verbatim and the app formats it as it does today.
    static func make<Rows: Sequence>(
        columns: [String],
        columnTypeNames: [String],
        rows: Rows,
        totalRows: UInt64? = nil,
        cut: Bool
    ) -> StoredResult where Rows.Element: Sequence, Rows.Element.Element == PluginCellValue {
        let builder = HostResultBuilder(index: 0, columns: hostColumns(names: columns, typeNames: columnTypeNames))
        var batch: [[HostCell]] = []
        batch.reserveCapacity(fillBatchRows)
        for row in rows {
            batch.append(row.map(HostCell.init(_:)))
            if batch.count >= fillBatchRows {
                _ = builder.append(rows: batch)
                batch.removeAll(keepingCapacity: true)
            }
        }
        if !batch.isEmpty {
            _ = builder.append(rows: batch)
        }
        builder.finish(totalRows: totalRows, cut: cut)
        return StoredResult(set: builder.set())
    }

    // ValueKind.other keeps every column untyped (ColumnType::untyped_text in the core), so the store returns the
    // driver value verbatim and sort/filter stay app-side. The cells here are the plugin's already-rendered text, so
    // a typed column would claim a kind its cells do not carry. The typed boundary is the plugin sink of #4523/#4531.
    private static func hostColumns(names: [String], typeNames: [String]) -> [HostColumn] {
        names.enumerated().map { index, name in
            HostColumn(name: name, typeName: index < typeNames.count ? typeNames[index] : "", valueKind: .other)
        }
    }
}

private extension HostCell {
    init(_ cell: PluginCellValue) {
        switch cell {
        case .null: self = .null
        case .text(let text): self = .text(text: text)
        case .bytes(let bytes): self = .bytes(bytes: bytes)
        }
    }
}

// A windowed reader over one `StoredResult`, the macOS side of the window ABI (ADR 0003, 0063). It keeps a cursor that
// packs cells between fetches, so it belongs to one thread; the grid keeps one for its draw and a cold reader opens its
// own. Not Sendable.
final class StoredResultReader {
    private let cursor: ResultCursor

    init?(_ set: TableProFFI.ResultSet) {
        guard let cursor = ResultCursor(set) else { return nil }
        self.cursor = cursor
    }

    // The rows from `firstRow` and the columns from `firstColumn` the store holds, up to the counts asked for, each
    // cell cut at `maxCharacters`. nil when the window's text could pass 4 GiB. Valid until the next window.
    func window(
        firstRow: Int,
        rowCount: Int,
        firstColumn: Int,
        columnCount: Int,
        maxCharacters: Int,
        keepLineBreaks: Bool = false
    ) -> ResultWindow? {
        guard firstRow >= 0, firstColumn >= 0, rowCount >= 0, columnCount >= 0 else { return nil }
        return cursor.fetch(
            firstRow: UInt64(firstRow),
            rowCount: UInt32(clamping: rowCount),
            firstColumn: UInt32(clamping: firstColumn),
            columnCount: UInt32(clamping: columnCount),
            maxCharacters: UInt32(clamping: maxCharacters),
            keepLineBreaks: keepLineBreaks
        )
    }
}
