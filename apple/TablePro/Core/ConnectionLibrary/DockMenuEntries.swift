//
//  DockMenuEntries.swift
//  TablePro
//

import AppKit
import Foundation

// The connections the Dock menu offers: the few most recent, then the favorites not already among them.
struct DockMenuEntries {
    static let recentLimit = 5

    let recent: [DatabaseConnection]
    let favorites: [DatabaseConnection]

    init(connections: [DatabaseConnection], lastConnected: [UUID: Date]) {
        let recent = connections
            .compactMap { connection in lastConnected[connection.id].map { (connection, $0) } }
            .sorted { $0.1 > $1.1 }
            .prefix(Self.recentLimit)
            .map(\.0)
        let recentIds = Set(recent.map(\.id))
        self.recent = recent
        favorites = connections
            .filter { $0.isFavorite && !recentIds.contains($0.id) }
            .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    @MainActor
    static func header(_ title: String) -> NSMenuItem {
        if #available(macOS 14.0, *) {
            return NSMenuItem.sectionHeader(title: title)
        }
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.isEnabled = false
        return item
    }
}
