//
//  InvalidIndexNote.swift
//  TablePro
//

import Foundation

internal struct InvalidIndexNote: Equatable {
    internal let title: String
    internal let detail: String

    internal init?(indexes: [IndexInfo]) {
        let names = indexes.filter { !$0.isValid }.map(\.name)
        guard !names.isEmpty else { return nil }
        title = names.count == 1 ? String(localized: "Invalid Index") : String(localized: "Invalid Indexes")
        let list = ListFormatter.localizedString(byJoining: names)
        let format = names.count == 1
            ? String(localized: "%@ is invalid, so queries skip it and exports leave it out. Drop it, or rebuild it with REINDEX.")
            : String(localized: "%@ are invalid, so queries skip them and exports leave them out. Drop them, or rebuild them with REINDEX.")
        detail = String(format: format, list)
    }
}
