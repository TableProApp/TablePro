//
//  ExplainVariantMenuDelegate.swift
//  TablePro
//

import AppKit
import TableProPluginKit

// Query > Explain With lists the plans the key window's engine declares; filled on open, like the other driver menus.
@MainActor
final class ExplainVariantMenuDelegate: NSObject, NSMenuDelegate {
    static let action = #selector(MainSplitViewController.explainQueryVariant(_:))

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let controller = NSApp.target(forAction: Self.action, to: nil, from: nil) as? MainSplitViewController
        for variant in controller?.commandActions?.explainVariants ?? [] {
            let item = NSMenuItem(title: variant.label, action: Self.action, keyEquivalent: "")
            item.target = nil
            item.representedObject = variant.id
            menu.addItem(item)
        }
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
