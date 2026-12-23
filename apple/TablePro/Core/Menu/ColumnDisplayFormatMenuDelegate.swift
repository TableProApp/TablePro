//
//  ColumnDisplayFormatMenuDelegate.swift
//  TablePro
//

import AppKit

// Data > Column > Display As, filled when it opens: the formats depend on the type of the active cell's column.
@MainActor
final class ColumnDisplayFormatMenuDelegate: NSObject, NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        let action = #selector(DataGridViewController.setDisplayFormatFromMenu(_:))
        Self.fill(menu, from: NSApp.target(forAction: action, to: nil, from: nil) as? DataGridViewController)
    }

    static func fill(_ menu: NSMenu, from grid: DataGridViewController?) {
        menu.removeAllItems()
        guard let grid, grid.gridCommands.offers(.displayAs), let column = grid.activeColumn,
              let formats = grid.displayAsItem(for: column)?.submenu else {
            menu.addItem(MenuPlaceholder.item())
            return
        }
        // An item belongs to one menu, so it leaves the one it was built in.
        let items = formats.items
        formats.removeAllItems()
        for item in items {
            menu.addItem(item)
        }
    }

    // Keeps AppKit's key-equivalent search from rebuilding the menu on every modified keystroke.
    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}
