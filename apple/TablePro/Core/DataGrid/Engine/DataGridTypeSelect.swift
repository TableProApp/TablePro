//
//  DataGridTypeSelect.swift
//  TablePro
//

import Foundation

// AppKit asks for one match per search through nextTypeSelectMatchFromRow, so the grid scans the active
// column once here instead of handing back a string per row (which read and cached every row's display text).
enum DataGridTypeSelect {
    // The prefix match AppKit's own type-select does: case- and diacritic-insensitive, anchored at the start.
    static func matches(_ text: String, prefix: String) -> Bool {
        guard !prefix.isEmpty else { return true }
        return text.range(of: prefix, options: [.caseInsensitive, .diacriticInsensitive, .anchored]) != nil
    }

    // The first display row whose text prefix-matches, searching start->end and wrapping once, or -1. `text`
    // reads the active column for a display row and returns nil for a row that cannot be read.
    static func firstMatch(
        count: Int,
        startRow: Int,
        endRow: Int,
        prefix: String,
        text: (Int) -> String?
    ) -> Int {
        guard count > 0 else { return -1 }
        var row = max(0, min(startRow, count - 1))
        for _ in 0..<count {
            if let candidate = text(row), matches(candidate, prefix: prefix) {
                return row
            }
            if row == endRow { break }
            row += 1
            if row >= count { row = 0 }
        }
        return -1
    }
}
