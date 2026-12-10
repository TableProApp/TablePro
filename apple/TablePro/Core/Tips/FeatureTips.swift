//
//  FeatureTips.swift
//  TablePro
//

import SwiftUI
import TipKit

@available(macOS 14.0, *)
internal struct KeepTableOpenTip: Tip {
    static let tipId = "keep-table-open"
    static let previewTabReplaced = Tips.Event(id: "preview-tab-replaced")

    var id: String { Self.tipId }

    var title: Text {
        Text("Keep a Table Open")
    }

    var message: Text? {
        Text("A single click opens each table in the same preview tab. Double-click a table, or press Return, to keep it open.")
    }

    var image: Image? {
        Image(systemName: "square.on.square")
    }

    // The first replacement is when a table vanishes without a word.
    static let replacementsCounted = 1

    var rules: [Rule] {
        #Rule(Self.previewTabReplaced) { $0.donations.count >= 1 }
    }

    var options: [any TipOption] {
        Tips.MaxDisplayCount(1)
    }
}

@available(macOS 14.0, *)
internal struct OpenQuicklyTip: Tip {
    static let tipId = "open-quickly"
    static let sidebarTableOpened = Tips.Event(id: "sidebar-table-opened")

    private let messageText: String

    init(shortcut: String? = nil) {
        messageText = FeatureTipCopy.openQuicklyMessage(shortcut: shortcut)
    }

    var id: String { Self.tipId }

    var title: Text {
        Text("Open Any Table by Name")
    }

    var message: Text? {
        Text(verbatim: messageText)
    }

    static let opensCounted = 1

    var rules: [Rule] {
        #Rule(Self.sidebarTableOpened) { $0.donations.count >= 1 }
    }

    var options: [any TipOption] {
        Tips.MaxDisplayCount(2)
    }
}

@available(macOS 14.0, *)
internal struct FindPastQueriesTip: Tip {
    static let tipId = "find-past-queries"
    static let editorQueryRan = Tips.Event(id: "editor-query-ran")

    private let messageText: String

    init(shortcut: String? = nil) {
        messageText = FeatureTipCopy.findPastQueriesMessage(shortcut: shortcut)
    }

    var id: String { Self.tipId }

    var title: Text {
        Text("Find Past Queries")
    }

    var message: Text? {
        Text(verbatim: messageText)
    }

    var image: Image? {
        Image(systemName: "clock")
    }

    // The rule counts donations for all time, so this many make every later one change nothing.
    // The macro takes a literal, so the number is written twice.
    static let queryRunsCounted = 1

    var rules: [Rule] {
        #Rule(Self.editorQueryRan) { $0.donations.count >= 1 }
    }

    var options: [any TipOption] {
        Tips.MaxDisplayCount(1)
    }
}

@available(macOS 14.0, *)
internal struct UnsavedEditsTip: Tip {
    static let tipId = "unsaved-edits"
    static let editStaged = Tips.Event(id: "edit-staged")
    static let editsCounted = 1

    var id: String { Self.tipId }

    var title: Text {
        Text("Unsaved Changes")
    }

    var message: Text? {
        Text("Your edits aren't in the database until you click Save.")
    }

    var rules: [Rule] {
        #Rule(Self.editStaged) { $0.donations.count >= 1 }
    }

    var options: [any TipOption] {
        Tips.MaxDisplayCount(1)
    }
}

// Whether a tip still needs a donation. An invalidated tip never shows again, and a rule that counts
// donations for all time is met for good at `enough`. A rule with a window passes nil: its donations
// age out, so only invalidation ends it.
@available(macOS 14.0, *)
internal enum FeatureTipDonation {
    static func isNeeded(status: Tips.Status, donations: Int, enough: Int?) -> Bool {
        if case .invalidated = status { return false }
        guard let enough else { return true }
        return donations < enough
    }
}

internal enum FeatureTipCopy {
    static func openQuicklyMessage(shortcut: String?) -> String {
        guard let shortcut, !shortcut.isEmpty else {
            return String(localized: "Choose Navigate > Open Quickly… and type part of a name to open a table, database, or saved query.")
        }
        return String(
            format: String(localized: "Press %@ and type part of a name to open a table, database, or saved query."),
            shortcut
        )
    }

    static func findPastQueriesMessage(shortcut: String?) -> String {
        guard let shortcut, !shortcut.isEmpty else {
            return String(localized: "Every query you run is saved. Choose View > Show Query History to search them and load one back into the editor.")
        }
        return String(
            format: String(localized: "Every query you run is saved. Press %@ to search them and load one back into the editor."),
            shortcut
        )
    }
}

@available(macOS 14.0, *)
internal enum FeatureTipCatalog {
    static var ids: [String] {
        [KeepTableOpenTip.tipId, OpenQuicklyTip.tipId, FindPastQueriesTip.tipId, UnsavedEditsTip.tipId]
    }

    static func types(for ids: Set<String>) -> [any Tip.Type] {
        var types: [any Tip.Type] = []
        if ids.contains(KeepTableOpenTip.tipId) { types.append(KeepTableOpenTip.self) }
        if ids.contains(OpenQuicklyTip.tipId) { types.append(OpenQuicklyTip.self) }
        if ids.contains(FindPastQueriesTip.tipId) { types.append(FindPastQueriesTip.self) }
        if ids.contains(UnsavedEditsTip.tipId) { types.append(UnsavedEditsTip.self) }
        return types
    }
}
