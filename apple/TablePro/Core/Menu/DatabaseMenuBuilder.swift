//
//  DatabaseMenuBuilder.swift
//  TablePro
//

import AppKit

// Database-or-Schema titles are a closed set, never interpolated: System Settings binds an App Shortcut to the exact title.
@MainActor
enum DatabaseMenuBuilder {
    static let identifier = NSUserInterfaceItemIdentifier("menu.database")
    static let serverIdentifier = NSUserInterfaceItemIdentifier("menu.database.server")
    static let liveMessagesIdentifier = NSUserInterfaceItemIdentifier("menu.database.liveMessages")
    static let openInClientIdentifier = NSUserInterfaceItemIdentifier("menu.database.openInClient")
    static let openSSHShellIdentifier = NSUserInterfaceItemIdentifier("menu.database.openSSHShell")
    static let compareIdentifier = NSUserInterfaceItemIdentifier("menu.database.compare")
    static let compareSeparatorIdentifier = NSUserInterfaceItemIdentifier("menu.database.compareSeparator")
    static let manualCommitFootnoteIdentifier = NSUserInterfaceItemIdentifier("menu.database.manualCommitFootnote")
    static let manualCommitUnavailableFootnoteIdentifier = NSUserInterfaceItemIdentifier(
        "menu.database.manualCommitUnavailableFootnote"
    )

    // Retained for the app's lifetime: `NSMenu.delegate` is unowned.
    private static let favoriteDatabaseDelegate = FavoriteDatabaseMenuDelegate()
    private static let maintenanceDelegate = MaintenanceMenuDelegate()
    private static let schemaDelegate = SchemaMenuDelegate()
    private static let sessionContextDelegate = SessionContextMenuDelegate()
    private static let safeModeDelegate = SafeModeMenuDelegate()

    static func build(keyboard: KeyboardSettings, modules: Set<AppModule> = []) -> NSMenuItem {
        let item = MenuItemFactory.menu(String(localized: "Database"), items: [
            MenuItemFactory.item(
                .switchConnection,
                action: #selector(MainSplitViewController.switchConnection(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .moveTabToConnection,
                action: #selector(MainSplitViewController.moveTabToConnection(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .openDatabase,
                action: #selector(MainSplitViewController.openContainerSwitcher(_:)),
                keyboard: keyboard
            ),
            schemaSubmenu(),
            favoriteDatabaseSubmenu(),
            MenuItemFactory.separator,
            newSubmenu(),
            objectSubmenu(keyboard: keyboard),
            MenuItemFactory.item(
                String(localized: "Search Database…"),
                action: #selector(MainSplitViewController.searchDatabase(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "View ER Diagram"),
                action: #selector(MainSplitViewController.showERDiagram(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Build Join Query…"),
                action: #selector(MainSplitViewController.buildJoinQuery(_:))
            ),
            MenuItemFactory.separator,
            serverSubmenu(keyboard: keyboard),
            safeModeSubmenu(),
            transactionSubmenu(keyboard: keyboard),
            MenuItemFactory.separator,
            // No ellipsis: the HIG keeps one for a command that asks for more input, and this asks for none.
            MenuItemFactory.item(
                String(localized: "Release File Lock"),
                action: #selector(MainSplitViewController.releaseFileLock(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Edit Connection…"),
                action: #selector(MainSplitViewController.editConnection(_:))
            ),
            MenuItemFactory.item(
                .disconnect,
                action: #selector(MainSplitViewController.requestDisconnect),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Reconnect"),
                action: #selector(MainSplitViewController.retryConnection)
            )
        ])
        item.identifier = identifier
        if let menu = item.submenu {
            applyModules(modules, to: menu)
        }
        return item
    }

    static func applyModules(_ modules: Set<AppModule>, to menu: NSMenu) {
        if let server = menu.items.first(where: { $0.identifier == serverIdentifier })?.submenu {
            applyLiveMessages(modules.contains(.liveMessages), to: server)
        }
        applyOpenInClient(modules.contains(.terminal), to: menu)
        applyOpenSSHShell(modules.contains(.terminal), to: menu)
        applyCompare(modules.contains(.compareSync), to: menu)
    }

    // Open in <client> follows Build Join Query…, titled at validation from the closed set the registry words, and exists
    // only while the Terminal module is on.
    private static func applyOpenInClient(_ enabled: Bool, to menu: NSMenu) {
        let existing = menu.items.first { $0.identifier == openInClientIdentifier }
        switch (enabled, existing) {
        case (true, nil):
            let anchor = menu.items.firstIndex { $0.action == #selector(MainSplitViewController.buildJoinQuery(_:)) }
            let item = MenuItemFactory.item(
                TerminalCLIRegistry.openTitle(for: nil),
                action: #selector(MainSplitViewController.openTerminalClient(_:))
            )
            item.identifier = openInClientIdentifier
            menu.insertItem(item, at: anchor.map { $0 + 1 } ?? menu.items.count)
        case (false, let item?):
            menu.removeItem(item)
        default:
            return
        }
    }

    // Open SSH Shell follows Open in <client>, whose module it shares.
    private static func applyOpenSSHShell(_ enabled: Bool, to menu: NSMenu) {
        let existing = menu.items.first { $0.identifier == openSSHShellIdentifier }
        switch (enabled, existing) {
        case (true, nil):
            let anchor = menu.items.firstIndex { $0.identifier == openInClientIdentifier }
            let item = MenuItemFactory.item(
                TerminalSSHShellLauncher.title,
                action: #selector(MainSplitViewController.openSSHShell(_:))
            )
            item.identifier = openSSHShellIdentifier
            menu.insertItem(item, at: anchor.map { $0 + 1 } ?? menu.items.count)
        case (false, let item?):
            menu.removeItem(item)
        default:
            return
        }
    }

    // Live Messages… sits with the other connection-wide tabs, and exists only while its module is on.
    private static func applyLiveMessages(_ enabled: Bool, to menu: NSMenu) {
        let existing = menu.items.first { $0.identifier == liveMessagesIdentifier }
        switch (enabled, existing) {
        case (true, nil):
            let anchor = menu.items.firstIndex { $0.action == #selector(MainSplitViewController.showTableHealth(_:)) }
            let item = MenuItemFactory.item(
                String(localized: "Live Messages…"),
                action: #selector(MainSplitViewController.openLiveMessages(_:))
            )
            item.identifier = liveMessagesIdentifier
            menu.insertItem(item, at: anchor.map { $0 + 1 } ?? menu.items.count)
        case (false, let item?):
            menu.removeItem(item)
        default:
            return
        }
    }

    // Closes the menu behind its own separator, and exists only while the Compare & Sync module is on.
    private static func applyCompare(_ enabled: Bool, to menu: NSMenu) {
        let existing = menu.items.filter { $0.identifier == compareIdentifier || $0.identifier == compareSeparatorIdentifier }
        switch (enabled, existing.isEmpty) {
        case (true, true):
            let separator = MenuItemFactory.separator
            separator.identifier = compareSeparatorIdentifier
            menu.addItem(separator)
            menu.addItem(compareSubmenu())
        case (false, false):
            existing.forEach { menu.removeItem($0) }
        default:
            return
        }
    }

    // The window's toolbar mirrored as menu commands (HIG). Nil target, so they validate to disabled unless it is key.
    private static func compareSubmenu() -> NSMenuItem {
        let submenu = MenuItemFactory.submenu(String(localized: "Compare"), items: [
            MenuItemFactory.item(
                String(localized: "Compare & Sync Databases…"),
                action: #selector(AppDelegate.compareAndSyncDatabases(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Save Comparison…"),
                action: #selector(CompareSyncWindowController.saveComparison(_:))
            ),
            savedComparisonsSubmenu(),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Compare Now"),
                action: #selector(CompareSyncWindowController.runComparison(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Swap Source and Target"),
                action: #selector(CompareSyncWindowController.swapEndpoints(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Comparison Options…"),
                action: #selector(CompareSyncWindowController.showOptions(_:))
            ),
            groupBySubmenu(),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Generate Script"),
                action: #selector(CompareSyncWindowController.generateScript(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Apply to Target…"),
                action: #selector(CompareSyncWindowController.applyToTarget(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Stop Comparison"),
                action: #selector(CompareSyncWindowController.stopComparison(_:))
            )
        ])
        submenu.identifier = compareIdentifier
        return submenu
    }

    // Validation checks the grouping in use, so the window's state shows here as it did in its toolbar menu.
    private static func groupBySubmenu() -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Group Results By"), items: CompareGrouping.allCases.map { grouping in
            let item = MenuItemFactory.item(grouping.title, action: #selector(CompareSyncWindowController.groupByChosen(_:)))
            item.representedObject = grouping.rawValue
            return item
        })
    }

    private static func savedComparisonsSubmenu() -> NSMenuItem {
        let item = MenuItemFactory.submenu(String(localized: "Saved Comparisons"), items: [])
        item.submenu?.delegate = CompareSavedComparisonsMenu.shared
        return item
    }

    private static func newSubmenu() -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "New"), items: [
            MenuItemFactory.item(
                String(localized: "New Database…"),
                action: #selector(MainSplitViewController.createNewDatabase(_:))
            ),
            MenuItemFactory.item(
                String(localized: "New Table…"),
                action: #selector(MainSplitViewController.createNewTable(_:))
            ),
            MenuItemFactory.item(
                String(localized: "New View…"),
                action: #selector(MainSplitViewController.createNewView(_:))
            ),
            MenuItemFactory.item(
                String(localized: "New Sequence…"),
                action: #selector(MainSplitViewController.createNewSequence(_:))
            ),
            MenuItemFactory.item(
                String(localized: "New Folder"),
                action: #selector(MainSplitViewController.createTableFolder(_:))
            )
        ])
    }

    // The sidebar's per-object commands, spelled as the sidebar spells them.
    private static func objectSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Object"), items: [
            MenuItemFactory.item(
                String(localized: "Show Table Structure"),
                action: #selector(MainSplitViewController.showTableStructure(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Edit View Definition…"),
                action: #selector(MainSplitViewController.editViewDefinition(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Show DDL"),
                action: #selector(MainSplitViewController.showObjectDDL(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy DDL"),
                action: #selector(MainSplitViewController.copyObjectDDL(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Run Routine…"),
                action: #selector(MainSplitViewController.runRoutine(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Edit Comment…"),
                action: #selector(MainSplitViewController.editObjectComment(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Refresh Materialized View…"),
                action: #selector(MainSplitViewController.refreshMaterializedView(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Set Next Value…"),
                action: #selector(MainSplitViewController.setSequenceNextValue(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Edit Sequence…"),
                action: #selector(MainSplitViewController.editSequence(_:))
            ),
            MenuItemFactory.separator,
            maintenanceSubmenu(),
            MenuItemFactory.item(
                .truncateTable,
                action: #selector(MainSplitViewController.truncateTable(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            // Mirrors the sidebar; one command with two names reads as two.
            MenuItemFactory.item(
                String(localized: "Copy To…"),
                action: #selector(MainSplitViewController.copyObjectsToDatabase(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Duplicate Database…"),
                action: #selector(MainSplitViewController.duplicateCurrentDatabase(_:))
            )
        ])
    }

    private static func serverSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Server"), items: [
            MenuItemFactory.item(
                .showServerDashboard,
                action: #selector(MainSplitViewController.showServerDashboard(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Users & Roles"),
                action: #selector(MainSplitViewController.showUsersAndRoles(_:))
            ),
            // The role selected in a table's Structure Privileges, which is read-only there.
            MenuItemFactory.item(
                String(localized: "Show in Users & Roles"),
                action: #selector(MainSplitViewController.showPrivilegeGranteeInUsersAndRoles(_:))
            ),
            MenuItemFactory.item(
                .showQueryInsights,
                action: #selector(MainSplitViewController.showQueryInsights(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Table Health"),
                action: #selector(MainSplitViewController.showTableHealth(_:))
            ),
            MenuItemFactory.separator,
            sessionContextSubmenu()
        ])
        container.identifier = serverIdentifier
        return container
    }

    // A fixed title with a checkmark inside: System Settings binds an App Shortcut to an exact title, so "Add" and "Remove" would break it.
    private static func favoriteDatabaseSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Favorite Database"), items: [])
        container.submenu?.delegate = favoriteDatabaseDelegate
        return container
    }

    private static func maintenanceSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Table Maintenance"), items: [])
        container.submenu?.delegate = maintenanceDelegate
        return container
    }

    // The menu-bar twin of the activity area's schema menu.
    private static func schemaSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Schema"), items: [])
        container.submenu?.delegate = schemaDelegate
        return container
    }

    // Whatever a driver publishes through `fetchSessionContexts`, such as Snowflake's warehouse and role.
    private static func sessionContextSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Session Context"), items: [])
        container.submenu?.delegate = sessionContextDelegate
        return container
    }

    private static func transactionSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Transaction"), items: [
            MenuItemFactory.item(
                String(localized: "Manual Commit"),
                action: #selector(MainSplitViewController.toggleManualCommit(_:))
            ),
            manualCommitFootnote(
                String(localized: "This database can't report an open transaction, so it commits each change."),
                identifier: manualCommitFootnoteIdentifier
            ),
            manualCommitFootnote(ManualCommit.unavailableExplanation, identifier: manualCommitUnavailableFootnoteIdentifier),
            MenuItemFactory.item(
                .commitTransaction,
                action: #selector(MainSplitViewController.commitOpenTransaction(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .rollbackTransaction,
                action: #selector(MainSplitViewController.rollBackOpenTransaction(_:)),
                keyboard: keyboard
            )
        ])
    }

    // Validation shows it under Manual Commit, which it shares an action with so it always validates as disabled.
    private static func manualCommitFootnote(_ text: String, identifier: NSUserInterfaceItemIdentifier) -> NSMenuItem {
        let item = MenuFootnote.unwrappedItem(text)
        item.action = #selector(MainSplitViewController.toggleManualCommit(_:))
        item.identifier = identifier
        item.isHidden = true
        return item
    }

    // No choice inside is called Safe Mode, so the submenu takes the name without a second item of the same title.
    private static func safeModeSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Safe Mode"), items: [])
        container.submenu?.delegate = safeModeDelegate
        return container
    }
}

// Filled from the Compare & Sync window in front when the menu opens; with none, it says there is nothing to load.
@MainActor
final class CompareSavedComparisonsMenu: NSObject, NSMenuDelegate {
    static let shared = CompareSavedComparisonsMenu()

    func menuNeedsUpdate(_ menu: NSMenu) {
        if let controller = NSApp.keyWindow?.windowController as? CompareSyncWindowController {
            controller.fillSavedComparisons(menu)
            return
        }
        menu.removeAllItems()
        let none = NSMenuItem(title: String(localized: "No Saved Comparisons"), action: nil, keyEquivalent: "")
        none.isEnabled = false
        menu.addItem(none)
    }
}
