//
//  AppMenuBuilder.swift
//  TablePro
//

import AppKit

@MainActor
enum AppMenuBuilder {
    static func build(servicesMenu: NSMenu) -> NSMenuItem {
        let services = NSMenuItem(title: String(localized: "Services"), action: nil, keyEquivalent: "")
        services.submenu = servicesMenu

        return MenuItemFactory.menu("TablePro", items: [
            MenuItemFactory.item(
                String(localized: "About TablePro"),
                action: #selector(AppDelegate.showAboutPanel(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Check for Updates…"),
                action: #selector(AppDelegate.checkForUpdates(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.settings, action: #selector(AppDelegate.openSettings(_:))),
            MenuItemFactory.item(
                String(localized: "Support TablePro"),
                action: #selector(AppDelegate.showSupport(_:))
            ),
            MenuItemFactory.item(
                String(localized: "MCP Activity…"),
                action: #selector(AppDelegate.openMCPActivity(_:))
            ),
            MenuItemFactory.separator,
            services,
            MenuItemFactory.separator,
            MenuItemFactory.item(.hideApp, action: #selector(NSApplication.hide(_:))),
            MenuItemFactory.item(.hideOthers, action: #selector(NSApplication.hideOtherApplications(_:))),
            MenuItemFactory.item(
                String(localized: "Show All"),
                action: #selector(NSApplication.unhideAllApplications(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.quit, action: #selector(NSApplication.terminate(_:)))
        ])
    }
}
