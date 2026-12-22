//
//  SidebarCreationMenuBuilder.swift
//  TablePro
//

import AppKit

@MainActor
internal enum SidebarCreationMenuBuilder {
    internal static func selector(for command: SidebarMenuCommand) -> Selector? {
        switch command {
        case .createTable:
            return #selector(MainSplitViewController.createNewTable(_:))
        case .createView:
            return #selector(MainSplitViewController.createNewView(_:))
        case .createSequence:
            return #selector(MainSplitViewController.createNewSequence(_:))
        case .createSchema:
            return #selector(MainSplitViewController.createSchema(_:))
        case .createDatabase:
            return #selector(MainSplitViewController.createNewDatabase(_:))
        case .tableFolder(.create(.browsed)):
            return #selector(MainSplitViewController.createTableFolder(_:))
        default:
            return nil
        }
    }

    // No target: each item reaches the window's controller through the responder chain, which
    // validates it exactly as it validates the Database menu item with the same selector.
    internal static func fill(_ menu: NSMenu, with sections: [DatabaseTreeMenuSection]) {
        menu.removeAllItems()
        menu.autoenablesItems = true
        let groups = sections
            .map { section in section.items.compactMap { makeItem($0) } }
            .filter { !$0.isEmpty }
        for (index, items) in groups.enumerated() {
            if index > 0 {
                menu.addItem(.separator())
            }
            for item in items {
                menu.addItem(item)
            }
        }
    }

    private static func makeItem(_ item: DatabaseTreeMenuItem) -> NSMenuItem? {
        guard case .command(let entry) = item, let action = selector(for: entry.command) else { return nil }
        return NSMenuItem(title: entry.title, action: action, keyEquivalent: "")
    }
}
