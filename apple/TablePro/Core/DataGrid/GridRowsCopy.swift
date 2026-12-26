//
//  GridRowsCopy.swift
//  TablePro
//

import AppKit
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
    // Cells staged as their column's default, which have no value until the server gives them one.
    var defaultedCells: [RowID: Set<Int>] = [:]

    private var columns: [String] { projection.columns(tableRows.columns) }
    private var columnTypes: [ColumnType] { projection.columnTypes(tableRows.columnTypes) }

    // Read a row at a time, so a long copy never holds a second table of values beside the text it writes.
    private var projectedRows: some Sequence<[PluginCellValue]> {
        rowIDs.lazy.compactMap { id in
            tableRows.row(withID: id).map { projection.values(Array($0.values)) }
        }
    }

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

    func csv() -> String {
        CsvRowConverter(columns: columns, columnTypes: columnTypes)
            .generateCsv(rows: projectedRows, includeHeaders: includeHeaders)
    }

    func markdown() -> String {
        MarkdownTableConverter(columns: columns, columnTypes: columnTypes).generateMarkdown(rows: projectedRows)
    }

    func json() -> String? {
        let output = ResultJsonSerializer.serialize(
            tableRows: tableRows,
            displayIDs: rowIDs,
            selectedDisplayIndices: [],
            defaultedCells: defaultedCells,
            columns: projection
        )
        return output.rowCount > 0 ? output.json : nil
    }

    func payload() -> GridRowsClipboardPayload {
        var copied: [Row] = []
        var absent: [Set<Int>] = []
        var expression: [Set<Int>] = []
        var types: [[Int: String]] = []
        copied.reserveCapacity(rowIDs.count)
        for id in rowIDs {
            guard let row = tableRows.row(withID: id) else { continue }
            copied.append(row)
            absent.append(tableRows.absentColumns(of: id))
            expression.append(expressionColumns[id] ?? [])
            types.append(tableRows.valueTypes(of: id))
        }
        return GridRowsClipboardPayload(
            columns: columns,
            copying: copied,
            absentColumns: absent,
            expressionColumns: expression,
            valueTypes: types,
            columnTypes: columnTypes,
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

// A block of cells as the grid showed it when the copy was made, read off the main actor like a row copy.
struct GridRangeCopySnapshot: Sendable {
    let tableRows: TableRows
    let order: DataGridRowOrder
    let selection: GridSelection
    let rows: ClosedRange<Int>
    let columns: [(position: Int, column: DataGridColumn)]
    let expressionColumns: [RowID: Set<Int>]

    // The block in the order the reader sees it, each field typed, NULL kept and staged SQL marked.
    func payload() -> GridCellsClipboardPayload {
        var lines: [[String?]] = []
        lines.reserveCapacity(rows.count)
        var expressionFields: [Int: Set<Int>] = [:]
        for displayRow in rows {
            guard let row = order.row(at: displayRow, in: tableRows) else {
                lines.append(Array(repeating: "", count: columns.count))
                continue
            }
            let expressions = expressionColumns[row.id] ?? []
            var fields: [String?] = []
            fields.reserveCapacity(columns.count)
            for (position, column) in columns {
                guard selection.contains(row: displayRow, displayColumn: position),
                      column.dataIndex < row.values.count else {
                    fields.append("")
                    continue
                }
                let cell = row.values[column.dataIndex]
                if expressions.contains(column.dataIndex), let sql = cell.asText {
                    expressionFields[lines.count, default: []].insert(fields.count)
                    fields.append(sql)
                    continue
                }
                fields.append(RowValueCopyFormatter.copyText(cell: cell, columnType: column.type))
            }
            lines.append(fields)
        }
        return GridCellsClipboardPayload(
            text: lines.map { $0.map { $0 ?? "NULL" }.joined(separator: "\t") }.joined(separator: "\n"),
            fields: lines,
            expressionFields: expressionFields.isEmpty ? nil : expressionFields
        )
    }
}

// Writes a grid copy of any size. One that is not ready at once empties the clipboard first, so nothing, here or in
// another app, pastes what was copied before it, and is written only if nothing else was copied meanwhile. The text is
// not a lazy pasteboard type: AppKit asks for those on the main thread, so a clipboard manager reading every copy would
// freeze the app until a long one was built. The HTML and the private payloads are lazy, since few pastes read them.
@MainActor
enum GridRowsCopy {
    // The clipboard as this copy emptied it. Every other write moves the change count, so a later copy ends the claim.
    private struct Claim {
        let changeCount: Int

        @MainActor var holds: Bool { ClipboardService.shared.changeCount == changeCount }
    }

    private static var lastCopy: Task<Void, Never>?
    // Up to here the copy is on the clipboard before the command returns, so a paste right behind it takes these rows.
    static let inlineRowLimit = 2_000

    static func write(_ snapshot: GridCopySnapshot) {
        // Built here, not inline: a ternary between a closure literal and nil trips the type-checker. HTML rides the
        // lazy provider only when the copy carries it (headers on).
        let lazyHTML: (@Sendable () -> String?)?
        if snapshot.includeHeaders {
            lazyHTML = { snapshot.html() }
        } else {
            lazyHTML = nil
        }
        write(rowCount: snapshot.rowIDs.count, building: { snapshot.tsv() }, commit: { tsv in
            ClipboardService.shared.writeRows(
                tsv: tsv,
                lazyHTML: lazyHTML,
                lazyGridRows: { snapshot.payload() }
            )
        })
    }

    static func write<Content: Sendable>(
        rowCount: Int,
        building build: @escaping @Sendable () -> Content?,
        commit: @escaping @MainActor (Content) -> Void
    ) {
        guard rowCount > inlineRowLimit else {
            guard let content = build() else {
                NSSound.beep()
                return
            }
            lastCopy?.cancel()
            commit(content)
            return
        }
        let claim = claimClipboard()
        lastCopy = Task { @MainActor in
            let content = await offMain(build)
            guard claim.holds else { return }
            guard let content else {
                NSSound.beep()
                return
            }
            commit(content)
        }
    }

    // For a copy that has to fetch values first, called once the fetch begins.
    static func whenLoaded(_ copy: @escaping @MainActor () -> Void) -> @MainActor () -> Void {
        let claim = claimClipboard()
        return {
            guard claim.holds else { return }
            copy()
        }
    }

    private static func claimClipboard() -> Claim {
        lastCopy?.cancel()
        return Claim(changeCount: ClipboardService.shared.clear())
    }

    @concurrent
    private static func offMain<Content: Sendable>(_ build: @Sendable () -> Content?) async -> Content? {
        Task.isCancelled ? nil : build()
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
