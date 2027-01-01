//
//  FileMenuBuilder.swift
//  TablePro
//

import AppKit

@MainActor
enum FileMenuBuilder {
    // Retained for the app's lifetime: `NSMenu.delegate` is unowned.
    private static let closeTitleDelegate = CloseCommandMenuDelegate()
    private static let importFormatDelegate = ImportFormatMenuDelegate()
    private static let revertToDelegate = QueryTabRevertMenuDelegate()
    private static let projectDelegate = ProjectMenuDelegate()
    private static let teamPublishDelegate = TeamPublishMenuDelegate()
    private static let vaultDelegate = VaultMenuDelegate()

    static let newTerminalTabIdentifier = NSUserInterfaceItemIdentifier("menu.file.newTerminalTab")

    // New Terminal Tab sits under New Tab, and exists only while the Terminal module is on.
    static func applyModules(_ modules: Set<AppModule>, keyboard: KeyboardSettings, to menu: NSMenu) {
        let existing = menu.items.first { $0.identifier == MenuItemFactory.identifier(for: .newTerminalTab) }
        switch (modules.contains(.terminal), existing) {
        case (true, nil):
            let anchor = menu.items.firstIndex { $0.identifier == MenuItemFactory.identifier(for: .newTab) }
            let item = MenuItemFactory.item(
                .newTerminalTab,
                action: #selector(MainSplitViewController.newTerminalTab(_:)),
                keyboard: keyboard
            )
            menu.insertItem(item, at: anchor.map { $0 + 1 } ?? 0)
        case (false, let item?):
            menu.removeItem(item)
        default:
            return
        }
    }

    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        let file = MenuItemFactory.menu(String(localized: "File"), items: [
            MenuItemFactory.item(.newConnection, action: #selector(AppDelegate.newConnection(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                String(localized: "New Group…"),
                action: #selector(WelcomeWindowController.newConnectionGroup(_:))
            ),
            MenuItemFactory.item(.newTab, action: #selector(MainSplitViewController.newEditorTab(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                String(localized: "Open in New Tab"),
                action: #selector(MainSplitViewController.openShownCodeInNewQueryTab(_:))
            ),
            MenuItemFactory.item(
                .manageConnections,
                action: #selector(AppDelegate.manageConnections(_:)),
                keyboard: keyboard
            ),
            projectSubmenu(),
            vaultSubmenu(),
            MenuItemFactory.separator,
            MenuItemFactory.item(.openFile, action: #selector(AppDelegate.openFile(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                String(localized: "Rename"),
                action: #selector(WelcomeWindowController.renameConnectionListSelection(_:))
            ),
            ItemHistoryMenuGroup.item(),
            MenuItemFactory.item(.copyPath, action: #selector(FavoritesNSOutlineView.copyPath(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .copyRelativePath,
                action: #selector(FavoritesNSOutlineView.copyRelativePath(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            // `performClose:` reaches every window, not only the editor; `EditorWindow` overrides it to close the front tab.
            MenuItemFactory.item(
                .closeTab,
                action: #selector(NSWindow.performClose(_:)),
                keyboard: keyboard,
                title: CloseCommandTitleResolver.windowTitle
            ),
            MenuItemFactory.item(
                .closeOtherTabs,
                action: #selector(MainSplitViewController.closeOtherTabs(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .closeTabsForOtherDatabases,
                action: #selector(MainSplitViewController.closeTabsForOtherContainers(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .closeAllTabs,
                action: #selector(MainSplitViewController.closeAllTabs(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .closeConnection,
                action: #selector(MainSplitViewController.closeConnection(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .reopenClosedTab,
                action: #selector(AppDelegate.reopenClosedTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .saveChanges,
                action: #selector(MainSplitViewController.saveDocument(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.saveAs, action: #selector(MainSplitViewController.saveDocumentAs(_:)), keyboard: keyboard),
            revertToSubmenu(),
            MenuItemFactory.separator,
            importSubmenu(keyboard: keyboard),
            exportSubmenu(keyboard: keyboard),
            sharingSeparator(),
            shareSubmenu(),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Back Up Database…"),
                action: #selector(MainSplitViewController.backupDatabase(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Restore Database…"),
                action: #selector(MainSplitViewController.restoreDatabase(_:))
            )
        ])
        file.submenu?.delegate = closeTitleDelegate
        return file
    }

    private static func sharingSeparator() -> NSMenuItem {
        let separator = MenuItemFactory.separator
        separator.identifier = SharingMenuGroup.separatorIdentifier
        return separator
    }

    private static func shareSubmenu() -> NSMenuItem {
        let teamSeparator = MenuItemFactory.separator
        teamSeparator.identifier = SharingMenuGroup.teamSeparatorIdentifier
        let container = MenuItemFactory.submenu(String(localized: "Share"), items: [
            MenuItemFactory.item(
                String(localized: "Share Query…"),
                action: #selector(MainSplitViewController.shareQuery(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Share Result…"),
                action: #selector(MainSplitViewController.shareQueryResult(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Manage Shared Links…"),
                action: #selector(AppDelegate.manageSharedLinks(_:))
            ),
            teamSeparator,
            teamPublishSubmenu()
        ])
        container.identifier = SharingMenuGroup.identifier
        return container
    }

    // The scope the connection lists show, away from Import > Open Project Folder…, which scans a source folder.
    private static func projectSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Project"), items: [])
        container.submenu?.delegate = projectDelegate
        return container
    }

    private static func vaultSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Vault"), items: [])
        container.identifier = VaultMenuGroup.identifier
        container.submenu?.delegate = vaultDelegate
        container.isHidden = true
        return container
    }

    // The Favorites list's empty-area menu has the same command, which neither VoiceOver nor the keyboard reaches.
    private static func teamPublishSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Publish Saved Queries to Team"), items: [])
        container.identifier = TeamPublishMenuGroup.identifier
        container.submenu?.delegate = teamPublishDelegate
        container.isHidden = true
        return container
    }

    // The selected query tab's recent versions, filled when it opens. No shortcut: AppKit ignores one on this row.
    private static func revertToSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Revert To"), items: [])
        container.submenu?.delegate = revertToDelegate
        return container
    }

    private static func importSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        let commands: [NSMenuItem] = ImportCommand.allCases.flatMap { command -> [NSMenuItem] in
            let item = MenuItemFactory.item(command.title, action: command.menuAction)
            return command.startsGroup ? [MenuItemFactory.separator, item] : [item]
        }
        let container = MenuItemFactory.submenu(String(localized: "Import"), items: commands)
        container.submenu?.insertItem(.separator(), at: 0)
        container.submenu?.insertItem(importFormatsSubmenu(), at: 0)
        container.submenu?.insertItem(
            MenuItemFactory.item(.importData, action: #selector(MainSplitViewController.importData(_:)), keyboard: keyboard),
            at: 0
        )
        return container
    }

    // For a format the file's extension does not name; the toolbar's Import item fills the same list with the same class.
    private static func importFormatsSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Import Data From"), items: [])
        container.submenu?.delegate = importFormatDelegate
        return container
    }

    private static func exportSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Export"), items: [
            MenuItemFactory.item(.export, action: #selector(MainSplitViewController.exportTables(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .exportResults,
                action: #selector(MainSplitViewController.exportQueryResults(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Export Data Dictionary…"),
                action: #selector(MainSplitViewController.exportDataDictionary(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Export Connections…"),
                action: #selector(AppDelegate.exportConnections(_:))
            )
        ])
    }
}
