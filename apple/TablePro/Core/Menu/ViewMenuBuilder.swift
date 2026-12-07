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
            modeSubmenu(keyboard: keyboard),
            MenuItemFactory.separator,
            // These reveal a collapsed sidebar too, where its own scope control is off screen.
            MenuItemFactory.item(
                .showTablesList,
                action: #selector(MainSplitViewController.showTablesSidebarTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .showFavoritesList,
                action: #selector(MainSplitViewController.showFavoritesSidebarTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .toggleHistory,
                action: #selector(MainSplitViewController.toggleQueryHistory(_:)),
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
            MenuItemFactory.item(String(localized: "Wrap Text"), action: #selector(MainSplitViewController.toggleWrapText(_:)))
        ]
        return MenuItemFactory.menu(title, items: panes + content + sidebarItems() + windowItems())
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
                String(localized: "Show All Databases"),
                action: #selector(MainSplitViewController.showAllDatabases(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Filter Schemas…"),
                action: #selector(MainSplitViewController.filterSchemas(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Show All Schemas"),
                action: #selector(MainSplitViewController.showAllSchemas(_:))
            ),
            sidebarLayoutSubmenu(),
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

    // Browse and Agent as a checked pair sharing one selector, the shape the View As submenu uses.
    private static func modeSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        let items = ConnectionWorkspaceContentMode.allCases.map { mode -> NSMenuItem in
            let item = MenuItemFactory.item(
                mode.localizedTitle,
                action: #selector(MainSplitViewController.setContentModeFromMenu(_:))
            )
            item.representedObject = mode.rawValue
            return item
        }
        // One chord toggles; a key on one arm of the radio pair would leave the other unreachable from the keyboard.
        let container = MenuItemFactory.submenu(String(localized: "Mode"), items: items)
        let toggle = MenuItemFactory.item(
            .toggleAgentMode,
            action: #selector(MainSplitViewController.toggleContentModeFromMenu(_:)),
            keyboard: keyboard
        )
        container.submenu?.addItem(.separator())
        container.submenu?.addItem(toggle)
        return container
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

    private static func sidebarLayoutSubmenu() -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Sidebar Layout"), items: [
            MenuItemFactory.item(
                String(localized: "Sidebar as List"),
                action: #selector(MainSplitViewController.useFlatSidebarLayout(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Sidebar as Tree"),
                action: #selector(MainSplitViewController.useTreeSidebarLayout(_:))
            )
        ])
    }
}
