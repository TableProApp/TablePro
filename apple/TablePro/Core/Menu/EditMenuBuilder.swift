//
//  EditMenuBuilder.swift
//  TablePro
//

import AppKit

// Start Dictation and Emoji & Symbols are omitted on purpose: the system appends them to the Edit menu itself.
@MainActor
enum EditMenuBuilder {
    // A key of its own: French names this menu "Édition" but an Edit button "Modifier".
    static var title: String {
        String(localized: "menu.edit", defaultValue: "Edit", comment: "The Edit menu in the menu bar")
    }

    // Clear to Start and Select Last Command Output follow Clear Selection, and exist only while the Terminal module
    // is on.
    static func applyModules(_ modules: Set<AppModule>, keyboard: KeyboardSettings, to menu: NSMenu) {
        let terminal: [(ShortcutAction, Selector)] = [
            (.clearTerminal, #selector(MainSplitViewController.clearTerminal(_:))),
            (.selectTerminalCommandOutput, #selector(MainSplitViewController.selectTerminalCommandOutput(_:))),
        ]
        let identifiers = Set(terminal.map { MenuItemFactory.identifier(for: $0.0) })
        let existing = menu.items.filter { $0.identifier.map(identifiers.contains) == true }
        switch (modules.contains(.terminal), existing.isEmpty) {
        case (true, true):
            let anchor = menu.items.firstIndex { $0.identifier == MenuItemFactory.identifier(for: .clearSelection) }
            var index = anchor.map { $0 + 1 } ?? menu.items.count
            for (command, action) in terminal {
                menu.insertItem(MenuItemFactory.item(command, action: action, keyboard: keyboard), at: index)
                index += 1
            }
        case (false, false):
            existing.forEach(menu.removeItem)
        default:
            return
        }
    }

    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.menu(title, items: [
            MenuItemFactory.item(.undo, action: Selector(("undo:")), keyboard: keyboard),
            MenuItemFactory.item(.redo, action: Selector(("redo:")), keyboard: keyboard),
            MenuItemFactory.separator,
            MenuItemFactory.item(.cut, action: #selector(NSText.cut(_:)), keyboard: keyboard),
            MenuItemFactory.item(.copy, action: #selector(NSText.copy(_:)), keyboard: keyboard),
            copySpecialSubmenu(keyboard: keyboard),
            MenuItemFactory.item(.paste, action: #selector(NSText.paste(_:)), keyboard: keyboard),
            MenuItemFactory.item(.delete, action: #selector(NSText.delete(_:)), keyboard: keyboard),
            MenuItemFactory.separator,
            MenuItemFactory.item(.selectAll, action: #selector(NSText.selectAll(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .clearSelection,
                action: #selector(MainSplitViewController.clearSelection(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            findSubmenu(keyboard: keyboard)
        ])
    }

    private static func copySpecialSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Copy Special"), items: [
            MenuItemFactory.item(
                .copyCellValue,
                action: #selector(GridCopyCommandResponding.copyCellValue(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .copyRowsExplicit,
                action: #selector(GridRowCopyCommandResponding.copySelectedRows(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyWithHeaders,
                action: #selector(GridRowCopyCommandResponding.copyRowsWithHeaders(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyAsJson,
                action: #selector(GridRowCopyCommandResponding.copyRowsAsJson(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyAsCsv,
                action: #selector(GridCopyCommandResponding.copyRowsAsCsv(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyAsCsvWithHeaders,
                action: #selector(GridCopyCommandResponding.copyRowsAsCsvWithHeaders(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyAsMarkdown,
                action: #selector(GridCopyCommandResponding.copyRowsAsMarkdown(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .copyAsInClause,
                action: #selector(GridCopyCommandResponding.copyRowsAsInClause(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyAsInsert,
                action: #selector(GridCopyCommandResponding.copyRowsAsInsertStatements(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .copyAsUpdate,
                action: #selector(GridCopyCommandResponding.copyRowsAsUpdateStatements(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Copy Key Path"),
                action: #selector(TreeCopyCommandResponding.copyTreeKeyPaths(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy Key"),
                action: #selector(TreeCopyCommandResponding.copyTreeKeys(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy Link"),
                action: #selector(TreeCopyCommandResponding.copyTreeLink(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Copy Name"),
                action: #selector(DefinitionCopyCommandResponding.copyDefinitionNames(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy Definition"),
                action: #selector(DefinitionCopyCommandResponding.copyDefinitionStatements(_:))
            )
        ])
    }

    private static func findSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Find"), items: [
            MenuItemFactory.item(.find, action: #selector(MainSplitViewController.performFind(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .findAndReplace,
                action: #selector(MainSplitViewController.performFindAndReplace(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.findNext, action: #selector(MainSplitViewController.findNext(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .findPrevious,
                action: #selector(MainSplitViewController.findPrevious(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .useSelectionForFind,
                action: #selector(MainSplitViewController.useSelectionForFind(_:)),
                keyboard: keyboard
            )
        ])
    }
}
