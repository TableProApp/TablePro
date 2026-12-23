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
// selects one, a command a bordered toolbar button with its symbol and label, a menu a pull-down that shows its choice.
@MainActor
internal final class SecondaryWindowToolbar: NSObject, NSToolbarDelegate, NSToolbarItemValidation {
    enum Item {
        case modes(identifier: String, label: String, titles: [String], selection: CurrentValueSubject<Int, Never>)
        case button(identifier: String, label: String, symbol: String, perform: @MainActor () -> Void)
        case menu(
            identifier: String,
            label: String,
            symbol: String,
            help: String,
            choice: @MainActor () -> String,
            fill: @MainActor (NSMenu) -> Void
        )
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

    // Every command follows one condition. AppKit validates a toolbar after events, and a value that finishes loading
    // is none, so a change asks for it. Each item is asked: validateVisibleItems() skips one in the overflow menu.
    func enableCommands(while condition: CurrentValueSubject<Bool, Never>) {
        isCommandEnabled = { _ in condition.value }
        condition
            .removeDuplicates()
            .dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak toolbar = self.toolbar] _ in toolbar?.items.forEach { $0.validate() } }
            .store(in: &subscriptions)
    }

    private static func toolbarIdentifier(of item: Item) -> NSToolbarItem.Identifier {
        switch item {
        case .modes(let identifier, _, _, _), .button(let identifier, _, _, _), .menu(let identifier, _, _, _, _, _):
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
            case let .menu(identifier, label, symbol, help, choice, fill):
                let pullDown = ChoiceMenuToolbarItem(itemIdentifier: itemIdentifier)
                pullDown.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
                pullDown.isBordered = true
                pullDown.toolTip = help
                pullDown.isEnabledProvider = { [weak self] in self?.isCommandEnabled?(identifier) ?? true }
                pullDown.fill = fill
                pullDown.choiceProvider = { (name: label, choice: choice()) }
                let menu = NSMenu()
                menu.autoenablesItems = false
                menu.delegate = pullDown
                pullDown.menu = menu
                return pullDown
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

    // For state that changes without an event, which is what AppKit validates after.
    func refresh() {
        toolbar.items.forEach { $0.validate() }
    }
}

// A pull-down that draws its choice as the title. VoiceOver and the overflow menu read only the label, so that names
// the menu and the choice.
@MainActor
internal final class ChoiceMenuToolbarItem: StatefulMenuToolbarItem, NSMenuDelegate {
    internal var fill: (@MainActor (NSMenu) -> Void)?

    internal var choiceProvider: (@MainActor () -> (name: String, choice: String))? {
        didSet { applyChoice() }
    }

    // A toolbar title takes all the width it asks for and would push the other items into the overflow menu.
    private static let titleLimit = 28

    override internal func validate() {
        super.validate()
        applyChoice()
    }

    internal func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        // A pull-down takes item 0 as its title and never lists it.
        menu.addItem(NSMenuItem())
        fill?(menu)
    }

    internal static func shortened(_ text: String) -> String {
        guard text.count > titleLimit else { return text }
        let kept = titleLimit - 1
        return "\(text.prefix(kept - kept / 2))\u{2026}\(text.suffix(kept / 2))"
    }

    private func applyChoice() {
        guard let (name, choice) = choiceProvider?() else { return }
        let wantedTitle = Self.shortened(choice)
        if title != wantedTitle { title = wantedTitle }
        let wantedLabel = String(format: String(localized: "%1$@: %2$@"), name, choice)
        if label != wantedLabel { label = wantedLabel }
    }
}
