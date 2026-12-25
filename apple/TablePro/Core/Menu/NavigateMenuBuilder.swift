//
//  NavigateMenuBuilder.swift
//  TablePro
//

import AppKit

// Moving between tabs, connections, panes and places; Xcode names the same menu Navigate.
// Control-Command-1 to 4 stay free for the sidebar navigators (`CommandRegistry.navigatorKeys`).
@MainActor
enum NavigateMenuBuilder {
    static var title: String {
        String(localized: "menu.navigate", defaultValue: "Navigate", comment: "The Navigate menu in the menu bar")
    }

    // Jump to Previous and Next Prompt end the menu, and exist only while the Terminal module is on.
    static func applyModules(_ modules: Set<AppModule>, keyboard: KeyboardSettings, to menu: NSMenu) {
        let terminal: [(ShortcutAction, Selector)] = [
            (.previousTerminalPrompt, #selector(MainSplitViewController.jumpToPreviousTerminalPrompt(_:))),
            (.nextTerminalPrompt, #selector(MainSplitViewController.jumpToNextTerminalPrompt(_:))),
        ]
        let identifiers = Set(terminal.map { MenuItemFactory.identifier(for: $0.0) })
        let existing = menu.items.filter { $0.identifier.map(identifiers.contains) == true }
        switch (modules.contains(.terminal), existing.isEmpty) {
        case (true, true):
            menu.addItem(terminalSeparator())
            for (command, action) in terminal {
                menu.addItem(MenuItemFactory.item(command, action: action, keyboard: keyboard))
            }
        case (false, false):
            existing.forEach(menu.removeItem)
            menu.items.filter { $0.identifier == terminalSeparatorIdentifier }.forEach(menu.removeItem)
        default:
            return
        }
    }

    private static let terminalSeparatorIdentifier = NSUserInterfaceItemIdentifier("menu.navigate.terminalSeparator")

    private static func terminalSeparator() -> NSMenuItem {
        let separator = NSMenuItem.separator()
        separator.identifier = terminalSeparatorIdentifier
        return separator
    }

    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        let history: [NSMenuItem] = [
            MenuItemFactory.item(
                .quickSwitcher,
                action: #selector(MainSplitViewController.openQuickSwitcher(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.navigateBack, action: #selector(MainSplitViewController.navigateBack(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .navigateForward,
                action: #selector(MainSplitViewController.navigateForward(_:)),
                keyboard: keyboard
            )
        ]
        let connections: [NSMenuItem] = [
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .showPreviousWorkspace,
                action: #selector(MainSplitViewController.showPreviousWorkspace(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .showNextWorkspace,
                action: #selector(MainSplitViewController.showNextWorkspace(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            focusSubmenu(keyboard: keyboard),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .jumpToColumn,
                action: #selector(MainSplitViewController.jumpToColumn(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .previewFKReference,
                action: #selector(MainSplitViewController.previewFKReference(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Go to Referenced Row"),
                action: #selector(MainSplitViewController.goToReferencedRow(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Go to Referenced Row in New Tab"),
                action: #selector(DataGridViewController.openForeignKeyInNewTabFromMenu(_:))
            )
        ]
        return MenuItemFactory.menu(title, items: history + tabItems(keyboard: keyboard) + connections)
    }

    private static func tabItems(keyboard: KeyboardSettings) -> [NSMenuItem] {
        let stepping: [NSMenuItem] = [
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .showPreviousTab,
                action: #selector(MainSplitViewController.selectPreviousEditorTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .showNextTab,
                action: #selector(MainSplitViewController.selectNextEditorTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .switchToRecentTab,
                action: #selector(MainSplitViewController.switchToRecentTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .switchToLeastRecentTab,
                action: #selector(MainSplitViewController.switchToLeastRecentTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator
        ]
        let numbered = FixedCommand.numberedTabs.map { command in
            MenuItemFactory.item(
                command,
                action: #selector(MainSplitViewController.selectNumberedTab(_:)),
                tag: command.tabNumber ?? 0
            )
        }
        let last = MenuItemFactory.item(.selectLastTab, action: #selector(MainSplitViewController.selectLastEditorTab(_:)))
        return stepping + numbered + [last]
    }

    // Names a pane directly: Tab walks panes in reading order, and the SQL editor keeps Tab for itself.
    private static func focusSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Focus"), items: [
            MenuItemFactory.item(
                .focusConnections,
                action: #selector(MainSplitViewController.focusConnections(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .focusSidebarSearch,
                action: #selector(MainSplitViewController.focusSidebarFilter(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .focusObjectList,
                action: #selector(MainSplitViewController.focusObjectList(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.focusEditor, action: #selector(MainSplitViewController.focusEditor(_:)), keyboard: keyboard),
            MenuItemFactory.item(.focusResults, action: #selector(MainSplitViewController.focusResults(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .focusInspector,
                action: #selector(MainSplitViewController.focusInspector(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .focusAssistant,
                action: #selector(MainSplitViewController.focusAssistant(_:)),
                keyboard: keyboard
            )
        ])
    }
}
