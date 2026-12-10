//
//  ConnectionTagTokenField.swift
//  TablePro
//

import AppKit
import SwiftUI

internal enum ConnectionTagTokens {
    internal enum Entry: Equatable {
        case existing(UUID)
        case new(String)
    }

    // Names are stored lowercased, so a typed "Prod" is the tag "prod". Order is kept, repeats drop.
    internal static func normalized(_ name: String) -> String {
        name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }

    // The field reports unfinished text as a token too, so only a list that lost tokens and gained
    // nothing is a deletion; anything else waits for the field to commit.
    internal static func isRemoval(_ current: [String], from committed: [String]) -> Bool {
        guard current.count < committed.count else { return false }
        var remaining = Dictionary(committed.map { ($0, 1) }, uniquingKeysWith: +)
        for name in current {
            guard let count = remaining[name], count > 0 else { return false }
            remaining[name] = count - 1
        }
        return true
    }

    // How many more of each name one list holds than another.
    internal static func surplus(of names: [String], over base: [String]) -> [String: Int] {
        var counts = Dictionary(names.map { ($0, 1) }, uniquingKeysWith: +)
        for name in base {
            counts[name, default: 0] -= 1
        }
        return counts.filter { $0.value > 0 }
    }

    internal static func resolve(_ names: [String], among tags: [ConnectionTag]) -> [Entry] {
        var seen: Set<String> = []
        var entries: [Entry] = []
        for raw in names {
            let name = normalized(raw)
            guard !name.isEmpty, seen.insert(name).inserted else { continue }
            if let tag = tags.first(where: { $0.name.lowercased() == name }) {
                entries.append(.existing(tag.id))
            } else {
                entries.append(.new(name))
            }
        }
        return entries
    }
}

// Equal by name: AppKit re-reads a field being edited during layout and gets a fresh token for the typed text, so a
// token equal only to itself changed the value, and the field's size, on every pass until AppKit raised.
internal final class TagToken: NSObject {
    let name: String

    init(name: String) {
        self.name = name
    }

    override func isEqual(_ object: Any?) -> Bool {
        (object as? TagToken)?.name == name
    }

    override var hash: Int {
        name.hashValue
    }
}

// Finder's commands for one tag, from the token's own menu.
internal enum TagTokenCommand: Equatable {
    case remove(String)
    case setColor(String, ConnectionColor)
    case rename(String)
    case delete(String)
}

internal struct ConnectionTagTokenField: NSViewRepresentable {
    let tokens: [String]
    let completions: [String]
    // A change puts the cursor in the field, for the pull-down's New Tag.
    var focusRequest = 0
    var menuTag: (String) -> ConnectionTag? = { _ in nil }
    // Takes the committed names and returns the ones that were kept.
    let onChange: ([String]) -> [String]
    var onCommand: (TagTokenCommand) -> Void = { _ in }

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeNSView(context: Context) -> NSTokenField {
        let field = NSTokenField()
        field.delegate = context.coordinator
        field.tokenStyle = .rounded
        field.completionDelay = 0
        field.placeholderString = String(localized: "Add tags")
        field.cell?.wraps = false
        field.cell?.isScrollable = true
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.setAccessibilityLabel(String(localized: "Tags"))
        field.setAccessibilityIdentifier("connection-form-tag-field")
        field.objectValue = tokens.map(TagToken.init(name:))
        return field
    }

    func updateNSView(_ field: NSTokenField, context: Context) {
        context.coordinator.parent = self
        if context.coordinator.focusRequest != focusRequest {
            context.coordinator.focusRequest = focusRequest
            field.window?.makeFirstResponder(field)
        }
        // Only a change from outside, such as a tag picked in the menu, resets the field; a reset
        // would drop the text being typed.
        guard context.coordinator.committed != tokens else { return }
        context.coordinator.committed = tokens
        field.objectValue = tokens.map(TagToken.init(name:))
    }

    @MainActor
    final class Coordinator: NSObject, NSTokenFieldDelegate {
        var parent: ConnectionTagTokenField
        var committed: [String]

        var focusRequest: Int

        init(parent: ConnectionTagTokenField) {
            self.parent = parent
            self.committed = parent.tokens
            self.focusRequest = parent.focusRequest
        }

        func tokenField(_ tokenField: NSTokenField, hasMenuForRepresentedObject representedObject: Any) -> Bool {
            (representedObject as? TagToken).flatMap { parent.menuTag($0.name) } != nil
        }

        func tokenField(_ tokenField: NSTokenField, menuForRepresentedObject representedObject: Any) -> NSMenu? {
            guard let name = (representedObject as? TagToken)?.name, let tag = parent.menuTag(name) else { return nil }
            return TagTokenMenu.make(for: tag) { [weak self] command in self?.parent.onCommand(command) }
        }

        static func names(in field: NSTokenField) -> [String] {
            ((field.objectValue as? [Any]) ?? []).compactMap { ($0 as? TagToken)?.name }
        }

        func tokenField(
            _ tokenField: NSTokenField,
            completionsForSubstring substring: String,
            indexOfToken tokenIndex: Int,
            indexOfSelectedItem selectedIndex: UnsafeMutablePointer<Int>?
        ) -> [Any]? {
            let prefix = ConnectionTagTokens.normalized(substring)
            let taken = Set(committed)
            return parent.completions.filter { $0.hasPrefix(prefix) && !taken.contains($0) }
        }

        func tokenField(_ tokenField: NSTokenField, representedObjectForEditing editingString: String) -> Any? {
            let name = ConnectionTagTokens.normalized(editingString)
            return name.isEmpty ? nil : TagToken(name: name)
        }

        func tokenField(_ tokenField: NSTokenField, displayStringForRepresentedObject representedObject: Any) -> String? {
            (representedObject as? TagToken)?.name
        }

        func tokenField(_ tokenField: NSTokenField, editingStringForRepresentedObject representedObject: Any) -> String? {
            (representedObject as? TagToken)?.name
        }

        // The one place a typed name becomes a token: Return, a comma, a completion or leaving the field.
        func tokenField(_ tokenField: NSTokenField, shouldAdd tokens: [Any], at index: Int) -> [Any] {
            let added = tokens.compactMap { ($0 as? TagToken)?.name }
            let before = committed
            var next = before
            next.insert(contentsOf: added, at: min(max(index, 0), next.count))
            let accepted = commit(next)
            // A repeat or a tag that could not be stored never becomes a token.
            var room = ConnectionTagTokens.surplus(of: accepted, over: before)
            return tokens.filter { token in
                guard let name = (token as? TagToken)?.name, let count = room[name], count > 0 else { return false }
                room[name] = count - 1
                return true
            }
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTokenField else { return }
            let current = Self.names(in: field)
            guard ConnectionTagTokens.isRemoval(current, from: committed) else { return }
            commit(current)
        }

        func controlTextDidEndEditing(_ notification: Notification) {
            guard let field = notification.object as? NSTokenField else { return }
            let accepted = commit(Self.names(in: field))
            if Self.names(in: field) != accepted {
                field.objectValue = accepted.map(TagToken.init(name:))
            }
        }

        @discardableResult
        private func commit(_ names: [String]) -> [String] {
            guard names != committed else { return committed }
            committed = parent.onChange(names)
            return committed
        }
    }
}

// Remove, Color, Rename and Delete, worded as Finder words them for a tag.
@MainActor
internal enum TagTokenMenu {
    static func make(for tag: ConnectionTag, perform: @escaping (TagTokenCommand) -> Void) -> NSMenu {
        let menu = NSMenu()
        menu.addItem(TagTokenMenuItem(
            String(format: String(localized: "Remove Tag “%@”"), tag.name),
            run: { perform(.remove(tag.name)) }
        ))
        let colorItem = NSMenuItem(title: String(localized: "Color"), action: nil, keyEquivalent: "")
        let colors = NSMenu()
        for color in ConnectionColor.allCases where color != .none {
            let item = TagTokenMenuItem(color.displayName) { perform(.setColor(tag.name, color)) }
            item.setInformativeImage(ConnectionLibrarySymbols.tagImage(for: color))
            item.state = tag.color == color ? .on : .off
            colors.addItem(item)
        }
        colorItem.submenu = colors
        menu.addItem(colorItem)
        guard !tag.isPreset else { return menu }
        menu.addItem(TagTokenMenuItem(String(localized: "Rename Tag…")) { perform(.rename(tag.name)) })
        menu.addItem(.separator())
        menu.addItem(TagTokenMenuItem(
            String(format: String(localized: "Delete Tag “%@”…"), tag.name),
            run: { perform(.delete(tag.name)) }
        ))
        return menu
    }
}

private final class TagTokenMenuItem: NSMenuItem {
    private let run: () -> Void

    init(_ title: String, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(fire), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    @objc private func fire() {
        run()
    }
}
