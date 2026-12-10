//
//  TableAutoRefreshMenuDelegate.swift
//  TablePro
//

import AppKit

// Filled when it opens, so the checkmark names the selected tab's interval; validation dims the items off a table tab.
@MainActor
final class TableAutoRefreshMenuDelegate: NSObject, NSMenuDelegate {
    static let action = #selector(MainSplitViewController.setTableAutoRefreshInterval(_:))

    func menuNeedsUpdate(_ menu: NSMenu) {
        let controller = NSApp.target(forAction: Self.action, to: nil, from: nil) as? MainSplitViewController
        Self.populate(
            menu,
            current: controller?.tableAutoRefreshInterval,
            pauseNote: controller?.tableAutoRefreshPauseNote
        )
    }

    // The pause note says why a refresh that is on is not running; it has no other place since the status bar holds status only.
    internal static func populate(_ menu: NSMenu, current: TableAutoRefreshInterval?, pauseNote: String? = nil) {
        menu.removeAllItems()
        for interval in TableAutoRefreshInterval.allCases {
            let item = NSMenuItem(title: interval.title, action: action, keyEquivalent: "")
            item.target = nil
            item.representedObject = interval.rawValue
            item.state = interval == current ? .on : .off
            menu.addItem(item)
        }
        guard let pauseNote, current?.isOn == true else { return }
        menu.addItem(.separator())
        menu.addItem(MenuFootnote.item(pauseNote))
    }

    // Keeps AppKit's key-equivalent search from rebuilding the menu on every modified keystroke.
    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}
