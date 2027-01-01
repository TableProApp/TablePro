//
//  ItemHistoryMenuGroup.swift
//  TablePro
//

import AppKit

// File > Show History, for the team connection selected in the connection list. Hidden once every vault's server said it
// keeps no versions.
@MainActor
internal enum ItemHistoryMenuGroup {
    internal static let identifier = NSUserInterfaceItemIdentifier("file.showHistory")

    internal static func item() -> NSMenuItem {
        let item = MenuItemFactory.item(
            String(localized: "Show History"),
            action: #selector(WelcomeWindowController.showConnectionListHistory(_:))
        )
        item.identifier = identifier
        item.isHidden = true
        return item
    }

    internal static func update(in fileMenu: NSMenu) {
        apply(isShown: TeamLibrary.shared.mayHaveHistory, in: fileMenu)
    }

    internal static func apply(isShown: Bool, in fileMenu: NSMenu) {
        guard let item = fileMenu.items.first(where: { $0.identifier == identifier }), item.isHidden == isShown else { return }
        item.isHidden = !isShown
    }
}
