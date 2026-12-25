//
//  WorkspaceRailTypeSelect.swift
//  TablePro
//

import Foundation

// The rail answers type select itself: a row draws up to two names, and AppKit's default matcher reads one string per
// row from the cell's `textField`, an outlet the rail's cells leave empty.
//
// AppKit's range is circular: `startRow` included, `endRow` excluded, possibly wrapping past the last row, so
// `startRow == endRow` means one complete scan.
internal enum WorkspaceRailTypeSelect {
    internal static let noMatch = -1

    internal static func nextMatch(
        in entries: [WorkspaceRailEntry],
        from startRow: Int,
        to endRow: Int,
        search: String
    ) -> Int {
        nextMatch(inRows: entries.map { [$0.connection.name, $0.container] }, from: startRow, to: endRow, search: search)
    }

    // One list of names per row, in row order.
    internal static func nextMatch(
        inRows rows: [[String]],
        from startRow: Int,
        to endRow: Int,
        search: String
    ) -> Int {
        guard !search.isEmpty, rows.indices.contains(startRow) else { return noMatch }

        let stop = wrapped(endRow, count: rows.count)
        var row = startRow
        repeat {
            if rows[row].contains(where: { matchesPrefix($0, search: search) }) { return row }
            row = wrapped(row + 1, count: rows.count)
        } while row != stop
        return noMatch
    }

    // An out-of-range bound is a position on the same circle: an exclusive end spelled as the row count names row 0.
    private static func wrapped(_ row: Int, count: Int) -> Int {
        let remainder = row % count
        return remainder < 0 ? remainder + count : remainder
    }

    private static func matchesPrefix(_ value: String, search: String) -> Bool {
        guard !value.isEmpty else { return false }
        return value.range(
            of: search,
            options: [.anchored, .caseInsensitive, .diacriticInsensitive, .widthInsensitive],
            locale: .current
        ) != nil
    }
}
