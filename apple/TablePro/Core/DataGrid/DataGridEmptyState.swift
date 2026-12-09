//
//  DataGridEmptyState.swift
//  TablePro
//

import Foundation

// What a grid with no rows says in place of a bare grid, and which of its owner's actions it offers there.
struct DataGridEmptyState: Equatable {
    enum Kind: Equatable {
        case noRows
        case noMatchingRows
    }

    let kind: Kind
    // The table the rows come from, named in the message.
    let subject: String
    var offersImport = false
    // Only while the filter bar is hidden: an open bar already is where the filter gets edited.
    var offersEditFilter = false
}
