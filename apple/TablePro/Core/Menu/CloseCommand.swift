//
//  CloseCommand.swift
//  TablePro
//

import AppKit

// Xcode, Terminal and Finder ship one Close item on Command-W retitled from the front window; AppKit retitles nothing itself.
@MainActor
internal protocol CloseCommandNaming: AnyObject {
    // `nil` claims the command without renaming it, so the resolver falls back to the responder's window.
    var closeCommandTitle: String? { get }
}

// Every `NSWindow` implements `performClose:`, so the command always resolves: the connections strip while it holds the keyboard, else the key window.
@MainActor
internal enum CloseCommandTitleResolver {
    internal static var windowTitle: String { String(localized: "Close Window") }

    internal static func title(receiver: Any?, keyWindow: NSWindow?) -> String {
        if let named = (receiver as? CloseCommandNaming)?.closeCommandTitle { return named }
        if let named = (keyWindow as? CloseCommandNaming)?.closeCommandTitle { return named }
        return windowTitle
    }

    internal static func resolvedTitle() -> String {
        title(
            receiver: NSApp.target(forAction: #selector(NSWindow.performClose(_:)), to: nil, from: nil),
            keyWindow: NSApp.keyWindow
        )
    }
}

// Validation reaches only the resolved responder, so a title written there goes stale; the menu's delegate runs whichever window is key.
@MainActor
internal final class CloseCommandMenuDelegate: NSObject, NSMenuDelegate {
    // By action: the identifier names the shortcut, which `MainMenuKeyEquivalentSync` reads back on a rebind.
    internal static func closeItem(in menu: NSMenu) -> NSMenuItem? {
        menu.items.first { $0.action == #selector(NSWindow.performClose(_:)) }
    }

    internal func menuNeedsUpdate(_ menu: NSMenu) {
        Self.applyResolvedTitle(to: menu)
        SharingMenuGroup.update(in: menu)
        VaultMenuGroup.update(in: menu)
        ItemHistoryMenuGroup.update(in: menu)
    }

    @discardableResult
    internal static func applyResolvedTitle(to menu: NSMenu) -> NSMenuItem? {
        guard let item = closeItem(in: menu) else { return nil }
        retitle(item, to: CloseCommandTitleResolver.resolvedTitle())
        return item
    }

    // An unchanged title write still re-lays out an open menu and cancels tracking.
    internal static func retitle(_ item: NSMenuItem, to title: String) {
        guard item.title != title else { return }
        item.title = title
    }
}
