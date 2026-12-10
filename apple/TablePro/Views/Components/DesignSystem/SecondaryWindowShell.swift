//
//  SecondaryWindowShell.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

// A window a command opens beside the connection window (a value, a comparison): full-size content under a unified
// toolbar that holds the window's mode switcher and commands, the title naming what it shows and the subtitle where it
// came from.
@MainActor
internal enum SecondaryWindowShell {
    static let styleMask: NSWindow.StyleMask = [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView]

    static func makeWindow(
        identifier: String,
        title: String,
        subtitle: String?,
        size: NSSize,
        minSize: NSSize,
        toolbar: SecondaryWindowToolbar?,
        contentView: NSView
    ) -> ContentWindow {
        let window = makeWindow(identifier: identifier, size: size, minSize: minSize)
        window.title = title
        window.subtitle = subtitle ?? ""
        if let toolbar {
            window.toolbar = toolbar.toolbar
        }
        window.contentView = contentView
        return window
    }

    // The bare shell for a window that sets its own content: a split view controller, a document's window controller.
    static func makeWindow(identifier: String, size: NSSize, minSize: NSSize) -> ContentWindow {
        let window = ContentWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: styleMask,
            backing: .buffered,
            defer: false
        )
        window.identifier = NSUserInterfaceItemIdentifier(identifier)
        window.keepsKeyViewLoopCurrent()
        window.isReleasedWhenClosed = false
        window.minSize = minSize
        window.collectionBehavior = [.fullScreenPrimary]
        window.toolbarStyle = .unified
        return window
    }

    // A toolbar the content fills through SwiftUI's toolbar bridging; without one the window keeps a titlebar band.
    static func bridgedToolbar(identifier: String) -> NSToolbar {
        let toolbar = NSToolbar(identifier: NSToolbar.Identifier(identifier))
        toolbar.displayMode = .iconOnly
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        return toolbar
    }

    // The editor takes the keys as the window opens, so typing edits the value without a click first.
    static func focusFirstTextInput(in window: NSWindow) {
        guard let root = window.contentView else { return }
        var queue: [NSView] = [root]
        while !queue.isEmpty {
            let view = queue.removeFirst()
            if view is NSTextInputClient, view.acceptsFirstResponder, !view.isHiddenOrHasHiddenAncestor {
                window.makeFirstResponder(view)
                return
            }
            queue.append(contentsOf: view.subviews)
        }
    }

    // "orders, row 3"; a result with no table reads "Row 3".
    static func locationSubtitle(table: String?, row: Int?) -> String? {
        switch (table.flatMap { $0.isEmpty ? nil : $0 }, row) {
        case let (table?, row?):
            return String(format: String(localized: "%@, row %d"), table, row)
        case (nil, let row?):
            return String(format: String(localized: "Row %d"), row)
        case (let table?, nil):
            return table
        case (nil, nil):
            return nil
        }
    }
}

// The toolbar a secondary window shows. Items are system toolbar items: a mode switcher is an `NSToolbarItemGroup` that
// selects one, a command a bordered toolbar button with its symbol and label.
@MainActor
internal final class SecondaryWindowToolbar: NSObject, NSToolbarDelegate, NSToolbarItemValidation {
    enum Item {
        case modes(identifier: String, label: String, titles: [String], selection: CurrentValueSubject<Int, Never>)
        case button(identifier: String, label: String, symbol: String, perform: @MainActor () -> Void)
        case flexibleSpace
    }

    let toolbar: NSToolbar
    private let items: [Item]
    private var groups: [String: NSToolbarItemGroup] = [:]
    private var subscriptions: [AnyCancellable] = []
    private var actions: [String: @MainActor () -> Void] = [:]
    // Asked by toolbar validation for each command; nil leaves every command enabled.
    var isCommandEnabled: (@MainActor (String) -> Bool)?

    init(identifier: String, items: [Item]) {
        self.items = items
        toolbar = NSToolbar(identifier: NSToolbar.Identifier(identifier))
        super.init()
        toolbar.displayMode = .iconOnly
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        toolbar.delegate = self
    }

    private static func toolbarIdentifier(of item: Item) -> NSToolbarItem.Identifier {
        switch item {
        case .modes(let identifier, _, _, _), .button(let identifier, _, _, _):
            return NSToolbarItem.Identifier(identifier)
        case .flexibleSpace:
            return .flexibleSpace
        }
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        items.map(Self.toolbarIdentifier(of:))
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }

    func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        for item in items where Self.toolbarIdentifier(of: item) == itemIdentifier {
            switch item {
            case let .modes(identifier, label, titles, selection):
                let group = NSToolbarItemGroup(
                    itemIdentifier: itemIdentifier,
                    titles: titles,
                    selectionMode: .selectOne,
                    labels: titles,
                    target: self,
                    action: #selector(modeChosen(_:))
                )
                group.label = label
                group.selectedIndex = selection.value
                groups[identifier] = group
                subscriptions.append(selection.removeDuplicates().sink { [weak group] index in
                    guard let group, group.selectedIndex != index else { return }
                    group.selectedIndex = index
                })
                return group
            case let .button(identifier, label, symbol, perform):
                let button = NSToolbarItem(itemIdentifier: itemIdentifier)
                button.label = label
                button.toolTip = label
                button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
                button.isBordered = true
                button.target = self
                button.action = #selector(buttonPressed(_:))
                actions[identifier] = perform
                return button
            case .flexibleSpace:
                return nil
            }
        }
        return nil
    }

    @objc private func modeChosen(_ sender: NSToolbarItemGroup) {
        for item in items {
            guard case let .modes(identifier, _, _, selection) = item, groups[identifier] === sender else { continue }
            selection.send(sender.selectedIndex)
        }
    }

    @objc private func buttonPressed(_ sender: NSToolbarItem) {
        actions[sender.itemIdentifier.rawValue]?()
    }

    func validateToolbarItem(_ item: NSToolbarItem) -> Bool {
        isCommandEnabled?(item.itemIdentifier.rawValue) ?? true
    }
}
