//
//  ActivityScopeMenuDelegates.swift
//  TablePro
//

import AppKit

// The toolbar activity area's database and schema menus: the loaded list with the current one checked, then Other…
// for the full chooser. Filled on open from the window the responder chain resolves, the one the pick acts on.
@MainActor
final class ActivityDatabaseMenuDelegate: NSObject, NSMenuDelegate {
    static let action = #selector(MainSplitViewController.switchToDatabase(_:))
    static let otherAction = #selector(MainSplitViewController.openContainerSwitcher(_:))

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let controller = NSApp.target(forAction: Self.action, to: nil, from: nil) as? MainSplitViewController
        if let coordinator = controller?.commandActions?.coordinator {
            let connectionId = coordinator.connection.id
            let databases = DatabaseTreeMetadataService.shared.databases(for: connectionId)
            if databases.isEmpty {
                // Loaded here so the next open lists them; Other… reads the same list meanwhile.
                let databaseType = coordinator.connection.type
                Task {
                    await DatabaseTreeMetadataService.shared.loadDatabases(
                        connectionId: connectionId,
                        databaseType: databaseType
                    )
                }
            }
            let current = coordinator.activityContainer(.database) ?? ""
            ActivityScopeMenu.addFavorites(
                FavoriteDatabasesStorage.shared.favorites(for: connectionId),
                current: current,
                action: Self.action,
                to: menu
            )
            let sections = DatabaseSwitchList.sections(
                databases: databases,
                selected: SharedSidebarState.forConnection(connectionId).databaseFilterSelected,
                activeDatabase: current
            )
            ActivityScopeMenu.add(names: sections.user.map(\.name), current: current, action: Self.action, to: menu)
            ActivityScopeMenu.add(names: sections.system.map(\.name), current: current, action: Self.action, to: menu)
        }
        ActivityScopeMenu.addOther(action: Self.otherAction, to: menu)
    }

    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}

@MainActor
final class ActivitySchemaMenuDelegate: NSObject, NSMenuDelegate {
    static let action = #selector(MainSplitViewController.switchToSchema(_:))
    static let otherAction = #selector(MainSplitViewController.openSchemaSwitcher(_:))

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let controller = NSApp.target(forAction: Self.action, to: nil, from: nil) as? MainSplitViewController
        if let coordinator = controller?.commandActions?.coordinator {
            let connectionId = coordinator.connection.id
            let current = coordinator.activityContainer(.schema)
            let database = coordinator.schemaPickDatabase
            let sections = SchemaMenuModel.sections(
                all: Self.schemas(connectionId: connectionId, database: database, browsing: coordinator.browseDatabaseName),
                system: Set(PluginManager.shared.systemSchemaNames(for: coordinator.connection.type)),
                selected: SharedSidebarState.forConnection(connectionId).schemaFilter(for: database),
                active: current
            )
            ActivityScopeMenu.add(names: sections.user, current: current, action: Self.action, to: menu)
            ActivityScopeMenu.add(names: sections.system, current: current, action: Self.action, to: menu)
        }
        ActivityScopeMenu.addOther(action: Self.otherAction, to: menu)
    }

    // A query tab in another database picks among that database's schemas; the schema service holds the browsed one's.
    private static func schemas(connectionId: UUID, database: String, browsing: String) -> [String] {
        guard database != browsing else { return SchemaService.shared.schemas(for: connectionId) }
        let tree = DatabaseTreeMetadataService.shared
        let schemas = tree.schemas(connectionId: connectionId, database: database)
        if schemas.isEmpty {
            // Loaded here so the next open lists them; Other… reads the same database meanwhile.
            Task { await tree.loadSchemas(connectionId: connectionId, database: database) }
        }
        return schemas
    }

    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}

@MainActor
enum ActivityScopeMenu {
    static func add(names: [String], current: String?, action: Selector, to menu: NSMenu, separated: Bool = true) {
        guard !names.isEmpty else { return }
        if separated, !menu.items.isEmpty {
            menu.addItem(.separator())
        }
        for name in names {
            let item = NSMenuItem(title: name, action: action, keyEquivalent: "")
            item.target = nil
            item.representedObject = name
            item.state = name == current ? .on : .off
            menu.addItem(item)
        }
    }

    // Favorite databases head the menu, one header per environment (SC-5 A).
    static func addFavorites(
        _ favorites: Set<FavoriteDatabaseEntry>,
        current: String?,
        action: Selector,
        to menu: NSMenu
    ) {
        let groups = FavoriteDatabaseGrouping.groups(entries: favorites, searchText: "", filter: .all)
        for group in groups {
            if !menu.items.isEmpty {
                menu.addItem(.separator())
            }
            let onlyUnassigned = groups.count == 1 && group.environment == .unassigned
            menu.addItem(.sectionHeaderCompat(title: onlyUnassigned
                ? String(localized: "Favorites")
                : String(format: String(localized: "Favorites: %@"), group.environment.title)))
            add(names: group.entries.map(\.database), current: current, action: action, to: menu, separated: false)
        }
    }

    static func addOther(action: Selector, to menu: NSMenu) {
        if !menu.items.isEmpty {
            menu.addItem(.separator())
        }
        let item = NSMenuItem(title: String(localized: "Other…"), action: action, keyEquivalent: "")
        item.target = nil
        menu.addItem(item)
    }
}
