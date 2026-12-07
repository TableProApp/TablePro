//
//  ResultColumnsMenuDelegate.swift
//  TablePro
//

import AppKit

struct ResultColumnMenuState: Equatable {
    let columns: [String]
    let hidden: Set<String>

    var hasHiddenColumns: Bool { !hidden.isEmpty }
    var hasVisibleColumns: Bool { columns.contains { !hidden.contains($0) } }
}

// View > Columns. Filled when it opens, so each check names the selected result's columns; validation dims it elsewhere.
@MainActor
final class ResultColumnsMenuDelegate: NSObject, NSMenuDelegate {
    struct Resolution {
        let state: ResultColumnMenuState?
    }

    static let toggleAction = #selector(MainSplitViewController.toggleResultColumn(_:))

    private let resolveState: @MainActor () -> ResultColumnMenuState?
    // What the menu was last filled from. Its items validate against this, so opening it builds the catalog once, not per column.
    private(set) var resolution: Resolution?

    // Explicit, so `ResultColumnsMenuDelegate()` cannot resolve to NSObject's own `init()`.
    override convenience init() {
        self.init(resolveState: ResultColumnsMenuDelegate.keyWindowState)
    }

    init(resolveState: @escaping @MainActor () -> ResultColumnMenuState?) {
        self.resolveState = resolveState
    }

    static func keyWindowState() -> ResultColumnMenuState? {
        let controller = NSApp.target(forAction: toggleAction, to: nil, from: nil) as? MainSplitViewController
        return controller?.resultColumnMenuState
    }

    static var title: String {
        String(localized: "Columns")
    }

    static func fixedItems() -> [NSMenuItem] {
        [
            MenuItemFactory.item(
                String(localized: "Show All Columns"),
                action: #selector(MainSplitViewController.showAllResultColumns(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Hide All Columns"),
                action: #selector(MainSplitViewController.hideAllResultColumns(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Reset Columns"),
                action: #selector(MainSplitViewController.resetResultColumns(_:))
            )
        ]
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        let state = resolveState()
        resolution = Resolution(state: state)
        Self.populate(menu, state: state)
    }

    static func populate(_ menu: NSMenu, state: ResultColumnMenuState?) {
        menu.removeAllItems()
        for item in fixedItems() {
            menu.addItem(item)
        }
        guard let state, !state.columns.isEmpty else { return }
        menu.addItem(.separator())
        for name in state.columns {
            let item = NSMenuItem(title: name, action: toggleAction, keyEquivalent: "")
            item.target = nil
            item.representedObject = name
            item.state = state.hidden.contains(name) ? .off : .on
            menu.addItem(item)
        }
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
