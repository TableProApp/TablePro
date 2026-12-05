//
//  GridRowsCopy.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Everything a row copy needs to build its payloads off the main actor: a value snapshot of the rows, the
// selection as a plain id list, and the few rows that hold staged SQL. A million-row copy builds its text in a
// background task and its HTML and private payload only when a paste asks for that type.
struct GridCopySnapshot: Sendable {
    let tableRows: TableRows
    let rowIDs: [RowID]
    let projection: VisibleColumnProjection
    let includeHeaders: Bool
    // Data columns holding staged SQL, per row id. Bounded by the edited rows, so it is cheap to take on the main actor.
    let expressionColumns: [RowID: Set<Int>]

    private var columns: [String] { projection.columns(tableRows.columns) }
    private var columnTypes: [ColumnType] { projection.columnTypes(tableRows.columnTypes) }

    func tsv() -> String {
        let types = columnTypes
        var lines: [String] = includeHeaders ? [columns.joined(separator: "\t")] : []
        lines.reserveCapacity(rowIDs.count + (includeHeaders ? 1 : 0))
        for id in rowIDs {
            guard let row = tableRows.row(withID: id) else { continue }
            lines.append(Self.formatRowValues(projection.values(Array(row.values)), columnTypes: types).joined(separator: "\t"))
        }
        return lines.joined(separator: "\n")
    }

    func html() -> String? {
        guard includeHeaders else { return nil }
        let types = columnTypes
        var htmlRows: [[String]] = []
        htmlRows.reserveCapacity(rowIDs.count)
        for id in rowIDs {
            guard let row = tableRows.row(withID: id) else { continue }
            htmlRows.append(Self.formatRowValues(projection.values(Array(row.values)), columnTypes: types))
        }
        return HtmlTableEncoder.encode(rows: htmlRows, headers: columns)
    }

    func payload() -> GridRowsClipboardPayload {
        var copied: [Row] = []
        var absent: [Set<Int>] = []
        var expression: [Set<Int>] = []
        copied.reserveCapacity(rowIDs.count)
        for id in rowIDs {
            guard let row = tableRows.row(withID: id) else { continue }
            copied.append(row)
            absent.append(tableRows.absentColumns(of: id))
            expression.append(expressionColumns[id] ?? [])
        }
        return GridRowsClipboardPayload(
            columns: columns,
            copying: copied,
            absentColumns: absent,
            expressionColumns: expression,
            projection: projection
        )
    }

    static func formatRowValues(_ values: [PluginCellValue], columnTypes: [ColumnType]) -> [String] {
        values.enumerated().map { index, cell in
            switch cell {
            case .null:
                return "NULL"
            case .text(let value):
                let columnType = columnTypes.indices.contains(index) ? columnTypes[index] : nil
                return BlobFormattingService.shared.formatIfNeeded(value, columnType: columnType, for: .copy)
            case .bytes(let data):
                return BlobFormattingService.shared.format(data, for: .copy) ?? ""
            }
        }
    }
}

// Writes a row copy off the main actor: it builds the text in a background task, and when that lands it writes the
// clipboard only if the user has not copied something else meanwhile (the pasteboard's change count has not moved).
// The HTML and the private payload ride a lazy pasteboard provider, so they are built only when a paste asks for them.
@MainActor
enum GridRowsCopy {
    private static var lastCopy: Task<Void, Never>?

    static func write(_ snapshot: GridCopySnapshot) {
        let changeCount = ClipboardService.shared.changeCount
        lastCopy = Task { @MainActor in
            let tsv = await buildText(snapshot)
            guard !Task.isCancelled, ClipboardService.shared.changeCount == changeCount else { return }
            ClipboardService.shared.writeRows(
                tsv: tsv,
                lazyHTML: { snapshot.html() },
                lazyGridRows: { snapshot.payload() }
            )
        }
    }

    @concurrent
    private static func buildText(_ snapshot: GridCopySnapshot) async -> String {
        snapshot.tsv()
    }

    // Awaits the copy in flight, so a test reads the clipboard the copy wrote rather than the one before it.
    static func drainForTesting() async {
        await lastCopy?.value
    }
}

// The private grid payload travels as a binary property list, not JSON: it is smaller and faster to build over a
// large selection, and a paste reads it back the same way.
enum GridRowsPasteboardCoding {
    static func encode(_ payload: GridRowsClipboardPayload) -> Data? {
        let encoder = PropertyListEncoder()
        encoder.outputFormat = .binary
        return try? encoder.encode(payload)
    }

    static func decode(_ data: Data) -> GridRowsClipboardPayload? {
        try? PropertyListDecoder().decode(GridRowsClipboardPayload.self, from: data)
    }
}
