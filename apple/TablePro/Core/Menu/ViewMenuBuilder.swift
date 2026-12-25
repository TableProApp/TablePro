//
//  ViewMenuBuilder.swift
//  TablePro
//

import AppKit
import TableProConnectionLibrary

// A two-state toggle is built with its "Show" title; `validateMenuItem(_:)` flips it, where AppKit documents a title swap.
@MainActor
enum ViewMenuBuilder {
    // Retained for the app's lifetime: `NSMenu.delegate` is unowned.
    private static let columnsDelegate = ResultColumnsMenuDelegate()

    // A key of its own: "View" is also a database view, which French calls "Vue", while the menu is "Présentation".
    static var title: String {
        String(localized: "menu.view", defaultValue: "View", comment: "The View menu in the menu bar")
    }

    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        let panes: [NSMenuItem] = [
            MenuItemFactory.item(
                .toggleTableBrowser,
                action: #selector(NSSplitViewController.toggleSidebar(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .toggleWorkspaceRail,
                action: #selector(MainSplitViewController.toggleWorkspaceRail(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .toggleInspector,
                action: #selector(MainSplitViewController.toggleInspector(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .toggleAssistant,
                action: #selector(MainSplitViewController.toggleAssistant(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            navigatorsSubmenu(keyboard: keyboard),
            MenuItemFactory.item(
                .toggleHistory,
                action: #selector(MainSplitViewController.showQueryHistory(_:)),
                keyboard: keyboard
            )
        ]
        let content: [NSMenuItem] = [
            MenuItemFactory.separator,
            viewAsSubmenu(keyboard: keyboard),
            MenuItemFactory.item(
                .toggleResults,
                action: #selector(MainSplitViewController.toggleResults(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .toggleFilters,
                action: #selector(MainSplitViewController.toggleFilterBar(_:)),
                keyboard: keyboard
            ),
            columnsSubmenu(),
            // `toggleTabBar:` is the selector NSWindow's own item uses, so AppKit adds no second one.
            MenuItemFactory.item(
                .toggleTabBar,
                action: #selector(MainSplitViewController.toggleTabBar(_:)),
                keyboard: keyboard
            ),
            // A focused data grid answers this itself; the window answers for the selected tab's grid otherwise.
            MenuItemFactory.item(String(localized: "Wrap Text"), action: #selector(MainSplitViewController.toggleWrapText(_:))),
            // Checked while a table's DDL carries its OWNER TO and GRANT statements, as pg_dump writes them.
            MenuItemFactory.item(
                String(localized: "Include Owner and Privileges"),
                action: #selector(MainSplitViewController.toggleTableDDLAccess(_:))
            ),
            changesLayoutSubmenu(),
            MenuItemFactory.item(
                String(localized: "Expand All"),
                action: #selector(OutlineExpansionCommandResponding.expandAllRows(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Collapse All"),
                action: #selector(OutlineExpansionCommandResponding.collapseAllRows(_:))
            )
        ]
        return MenuItemFactory.menu(title, items: panes + content + sidebarItems() + windowItems())
    }

    // Version History's diff, as Xcode's comparison offers side by side and unified.
    private static func changesLayoutSubmenu() -> NSMenuItem {
        let layouts: [(String, TextDiffLayout)] = [
            (String(localized: "Split"), .split),
            (String(localized: "Unified"), .unified)
        ]
        return MenuItemFactory.submenu(String(localized: "Changes"), items: layouts.map { title, layout in
            let item = MenuItemFactory.item(title, action: #selector(MainSplitViewController.setChangesLayout(_:)))
            item.representedObject = layout.rawValue
            return item
        })
    }

    private static func columnsSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(ResultColumnsMenuDelegate.title, items: ResultColumnsMenuDelegate.fixedItems())
        container.submenu?.delegate = columnsDelegate
        return container
    }

    private static func sidebarItems() -> [NSMenuItem] {
        [
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Filter Databases…"),
                action: #selector(MainSplitViewController.filterDatabases(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Clear Database Filter"),
                action: #selector(MainSplitViewController.showAllDatabases(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Filter Schemas…"),
                action: #selector(MainSplitViewController.filterSchemas(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Clear Schema Filter"),
                action: #selector(MainSplitViewController.showAllSchemas(_:))
            ),
            // Titled by validation: Show All Schemas on the engines that group by schema.
            MenuItemFactory.item(
                String(localized: "Show All Databases"),
                action: #selector(MainSplitViewController.toggleShowAllContainers(_:))
            ),
            connectionSortSubmenu()
        ]
    }

    private static func windowItems() -> [NSMenuItem] {
        [
            MenuItemFactory.separator,
            MenuItemFactory.item(.zoomIn, action: #selector(ZoomCommandResponding.zoomIn(_:))),
            MenuItemFactory.item(.zoomOut, action: #selector(ZoomCommandResponding.zoomOut(_:))),
            MenuItemFactory.separator,
            MenuItemFactory.item(.showToolbar, action: #selector(NSWindow.toggleToolbarShown(_:))),
            MenuItemFactory.item(
                String(localized: "Customize Toolbar…"),
                action: #selector(NSWindow.runToolbarCustomizationPalette(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.enterFullScreen, action: #selector(NSWindow.toggleFullScreen(_:)))
        ]
    }

    // From the enum, so a mode cannot reach the toolbar switcher without a menu item and a key.
    private static func viewAsSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "View As"), items: ResultsViewMode.allCases.map { mode in
            let item = MenuItemFactory.item(
                mode.shortcutAction,
                action: #selector(MainSplitViewController.setResultView(_:)),
                keyboard: keyboard
            )
            item.representedObject = mode.rawValue
            return item
        })
    }

    private static func connectionSortSubmenu() -> NSMenuItem {
        MenuItemFactory.submenu(
            String(localized: "Sort Connections By"),
            items: WelcomeSortOption.allCases.map { option in
                let item = MenuItemFactory.item(
                    option.title,
                    action: #selector(WelcomeWindowController.sortConnectionList(_:))
                )
                item.representedObject = option.mode.rawValue
                return item
            }
        )
    }

    // These reveal a collapsed sidebar too, where its own navigator bar is off screen.
    private static func navigatorsSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        let items: [(ShortcutAction, Selector)] = [
            (.showObjectsNavigator, #selector(MainSplitViewController.showObjectsNavigator(_:))),
            (.showQueriesNavigator, #selector(MainSplitViewController.showQueriesNavigator(_:))),
            (.showHistoryNavigator, #selector(MainSplitViewController.showHistoryNavigator(_:))),
            (.showSearchNavigator, #selector(MainSplitViewController.showSearchNavigator(_:))),
        ]
        return MenuItemFactory.submenu(String(localized: "Navigators"), items: items.map { action, selector in
            MenuItemFactory.item(action, action: selector, keyboard: keyboard)
        })
    }
}
