//
//  SafeModeMenuDelegate.swift
//  TablePro
//

import AppKit
import TableProUIModels

// The picker's four choices and its switch as one menu, filled on open so the checkmarks follow the window's level.
// The Database menu and the toolbar's control share it; `NSMenu.delegate` is weak, so each builder keeps one alive.
@MainActor
final class SafeModeMenuDelegate: NSObject, NSMenuDelegate {
    private static let action = #selector(MainSplitViewController.setSafeModeLevel(_:))

    func menuNeedsUpdate(_ menu: NSMenu) {
        let controller = NSApp.target(forAction: Self.action, to: nil, from: nil) as? MainSplitViewController
        Self.populate(menu, with: controller?.safeModeStatus)
    }

    // A choice the floor rules out is left out, and its reason closes the list. Each item carries the level it sets,
    // so validation and the write read the same value; nil there dims it.
    internal static func populate(_ menu: NSMenu, with status: SafeModeStatus?, proof: DeviceOwnerProof = .recent) {
        menu.removeAllItems()
        let current = status?.level.presentation
        let options = SafeModeOptions(allowedStoredValues: (status?.offeredLevels ?? SafeModeLevel.allCases).map(\.rawValue))
        let asksForEveryStatement = current?.asksForEveryStatement ?? false
        for tile in SafeModeTile.allCases where options.offers(tile) {
            let target = options.choosing(tile, asksForEveryStatement: asksForEveryStatement).map(SafeModeLevel.init)
            menu.addItem(tileItem(tile, target: target, isCurrent: current?.tile == tile, everyStatement: asksForEveryStatement, proof: proof))
        }
        menu.addItem(.separator())
        menu.addItem(everyStatementItem(current: current, options: options))
        guard let explanation = status?.floor?.explanation else { return }
        menu.addItem(.separator())
        menu.addItem(MenuFootnote.item(explanation))
    }

    private static func tileItem(
        _ tile: SafeModeTile,
        target: SafeModeLevel?,
        isCurrent: Bool,
        everyStatement: Bool,
        proof: DeviceOwnerProof
    ) -> NSMenuItem {
        let item = NSMenuItem(title: tile.title(proof: proof), action: action, keyEquivalent: "")
        item.target = nil
        item.representedObject = target?.rawValue
        item.state = isCurrent ? .on : .off
        item.toolTip = tile.detail(asksForEveryStatement: tile.asks && everyStatement)
        item.setInformativeImage(NSImage(systemSymbolName: tile.symbolName(proof: proof), accessibilityDescription: nil))
        return item
    }

    // Moves between the two levels of the chosen Ask tile, so it is open only where the floor allows both.
    private static func everyStatementItem(current: SafeModePresentation?, options: SafeModeOptions) -> NSMenuItem {
        let item = NSMenuItem(title: everyStatementTitle, action: action, keyEquivalent: "")
        item.target = nil
        item.state = current?.asksForEveryStatement == true ? .on : .off
        if let current, options.offersEveryStatementSwitch(at: current) {
            item.representedObject = options.settingEveryStatement(!current.asksForEveryStatement, at: current)
                .map { SafeModeLevel($0).rawValue }
        }
        return item
    }

    internal static var everyStatementTitle: String {
        String(localized: "Ask for Every Statement")
    }

    // Stops AppKit's key-equivalent search from rebuilding a menu whose items carry no key equivalent.
    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}
