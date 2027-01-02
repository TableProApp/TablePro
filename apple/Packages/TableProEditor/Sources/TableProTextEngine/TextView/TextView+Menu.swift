//
//  TextView+Menu.swift
//  TableProTextEngine
//
//  Created by Khan Winter on 8/21/23.
//

import AppKit

extension TextView {
    override public func menu(for event: NSEvent) -> NSMenu? {
        guard event.type == .rightMouseDown else { return nil }

        moveSelectionForContextClick(event)

        let menu = super.menu(for: event) ?? standardEditingMenu()
        // AppKit adds AutoFill to any NSTextInputClient's menu: contacts, passwords and cards, none of which belong in code.
        menu.allowsContextMenuPlugIns = false
        return menu
    }

    private func standardEditingMenu() -> NSMenu {
        let menu = NSMenu()
        menu.items = [
            NSMenuItem(title: String(localized: "Cut"), action: #selector(cut(_:)), keyEquivalent: "x"),
            NSMenuItem(title: String(localized: "Copy"), action: #selector(copy(_:)), keyEquivalent: "c"),
            NSMenuItem(title: String(localized: "Paste"), action: #selector(paste(_:)), keyEquivalent: "v")
        ]
        return menu
    }

    // As NSTextView does: a click inside the selection keeps it, anywhere else selects the word under the pointer.
    private func moveSelectionForContextClick(_ event: NSEvent) {
        contextClickWordRange = nil
        guard isSelectable,
              let offset = layoutManager.textOffsetAtPoint(self.convert(event.locationInWindow, from: nil)) else {
            return
        }
        guard !selectionManager.textSelections.contains(where: { $0.range.contains(offset) }) else { return }

        let wordRange = findWordBoundary(at: offset)
        selectionManager.setSelectedRange(wordRange)
        selectionManager.textSelections.first?.pivot = wordRange.location
        contextClickWordRange = wordRange
    }
}
