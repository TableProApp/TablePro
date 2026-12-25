//
//  WindowMenuBuilder.swift
//  TablePro
//

import AppKit

// Data file windows still tab natively, so the window-tabbing commands stay; `NSWindow` validates them, so they dim outside a tab group.
// A connection window answers Move Tab to New Window itself, ahead of its `NSWindow`, and moves the selected editor tab.
// Owning `selectPreviousTab:` and `selectNextTab:` stops AppKit inserting its own pair, which took Control-Tab from Switch to Recent Tab.
@MainActor
enum WindowMenuBuilder {
    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.menu(String(localized: "Window"), items: [
            MenuItemFactory.item(.minimize, action: #selector(NSWindow.performMiniaturize(_:))),
            MenuItemFactory.item(
                String(localized: "Zoom"),
                action: #selector(NSWindow.performZoom(_:))
            ),
            MenuItemFactory.separator,
            // Safari keeps Pin Tab in Window too.
            MenuItemFactory.item(
                .pinTab,
                action: #selector(MainSplitViewController.togglePinnedEditorTab(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.renameTab, action: #selector(MainSplitViewController.renameEditorTab(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .keepTabOpen,
                action: #selector(MainSplitViewController.keepEditorTabOpen(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.showPreviousWindowTab, action: #selector(NSWindow.selectPreviousTab(_:)), keyboard: keyboard),
            MenuItemFactory.item(.showNextWindowTab, action: #selector(NSWindow.selectNextTab(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                String(localized: "Move Tab to New Window"),
                action: #selector(NSWindow.moveTabToNewWindow(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Merge All Windows"),
                action: #selector(NSWindow.mergeAllWindows(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.showWelcome, action: #selector(AppDelegate.manageConnections(_:)), keyboard: keyboard),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Bring All to Front"),
                action: #selector(NSApplication.arrangeInFront(_:))
            )
        ])
    }
}
