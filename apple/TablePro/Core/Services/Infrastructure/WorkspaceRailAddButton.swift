//
//  WorkspaceRailAddButton.swift
//  TablePro
//

import AppKit

// The strip's bottom bar: brings another connection into this window. Every item is a nil-targeted command the
// window or the app already answers, so the menu bar and this button cannot disagree.
@MainActor
internal final class WorkspaceRailAddButton: NSPopUpButton {
    internal init() {
        super.init(frame: .zero, pullsDown: true)
        translatesAutoresizingMaskIntoConstraints = false
        isBordered = false
        imagePosition = .imageOnly
        (cell as? NSPopUpButtonCell)?.arrowPosition = .noArrow
        setContentHuggingPriority(.required, for: .horizontal)
        setAccessibilityIdentifier("workspace-rail-add")
        setCellAccessibilityLabel(String(localized: "Open Connection"))
        toolTip = String(localized: "Open Connection")
        menu = Self.makeMenu()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("WorkspaceRailAddButton does not support NSCoder init")
    }

    internal static func makeMenu() -> NSMenu {
        let menu = NSMenu()
        // A pull-down draws its first item as the button face.
        let face = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        face.image = NSImage(systemSymbolName: "plus", accessibilityDescription: nil)
        menu.addItem(face)
        menu.addItem(NSMenuItem(
            title: String(localized: "Open Connection…"),
            action: #selector(MainSplitViewController.switchConnection(_:)),
            keyEquivalent: ""
        ))
        menu.addItem(NSMenuItem(
            title: String(localized: "New Connection…"),
            action: #selector(AppDelegate.newConnection(_:)),
            keyEquivalent: ""
        ))
        menu.addItem(.separator())
        menu.addItem(NSMenuItem(
            title: String(localized: "Welcome to TablePro"),
            action: #selector(AppDelegate.manageConnections(_:)),
            keyEquivalent: ""
        ))
        return menu
    }
}
