//
//  DataFileMenuGroup.swift
//  TablePro
//

import AppKit

// The Data menu's data file section, from its separator to the end of the menu, shows only while a data file window would receive its commands.
// A hidden submenu still matches its items' key equivalents (measured on macOS 27), so every leaf hides, not only the top items.
@MainActor
internal enum DataFileMenuGroup {
    internal static let separatorIdentifier = NSUserInterfaceItemIdentifier("data.dataFile.separator")

    private static let probeAction = #selector(DataFileSplitViewController.dataFileShowProperties(_:))

    internal static func isShown(forReceiver receiver: Any?) -> Bool {
        receiver is DataFileSplitViewController
    }

    internal static func update(in menu: NSMenu) {
        let receiver = NSApp.target(forAction: probeAction, to: nil, from: nil)
        setShown(isShown(forReceiver: receiver), in: menu)
    }

    internal static func items(in menu: NSMenu) -> ArraySlice<NSMenuItem> {
        guard let start = menu.items.firstIndex(where: { $0.identifier == separatorIdentifier }) else { return [] }
        return menu.items[start...]
    }

    internal static func setShown(_ shown: Bool, in menu: NSMenu) {
        let group = items(in: menu)
        // Runs on every modified keystroke, so nothing is written when the group already matches.
        guard group.contains(where: { $0.isHidden == shown }) else { return }
        for item in group {
            setHidden(!shown, item)
        }
    }

    private static func setHidden(_ hidden: Bool, _ item: NSMenuItem) {
        item.isHidden = hidden
        for child in item.submenu?.items ?? [] {
            setHidden(hidden, child)
        }
    }
}

// AppKit calls `menuNeedsUpdate` before the Data menu opens and, because this delegate has no `menuHasKeyEquivalent`, before it matches a key equivalent too.
@MainActor
internal final class DataMenuDelegate: NSObject, NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        DataFileMenuGroup.update(in: menu)
    }
}
