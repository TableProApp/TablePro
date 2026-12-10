//
//  GroupPopUpButton.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProConnectionLibrary

// Nesting is the menu's indentation level: leading spaces are read aloud and land on the wrong side in right-to-left.
internal struct GroupMenuEntry: Equatable, Identifiable {
    internal let id: UUID?
    internal let title: String
    internal let indentationLevel: Int
    internal let color: ConnectionColor
    internal let iconName: String?
    internal let isEnabled: Bool
    internal let hasSeparatorAbove: Bool

    internal init(
        id: UUID?,
        title: String,
        indentationLevel: Int = 0,
        color: ConnectionColor = .none,
        iconName: String? = nil,
        isEnabled: Bool = true,
        hasSeparatorAbove: Bool = false
    ) {
        self.id = id
        self.title = title
        self.indentationLevel = indentationLevel
        self.color = color
        self.iconName = iconName
        self.isEnabled = isEnabled
        self.hasSeparatorAbove = hasSeparatorAbove
    }
}

internal enum GroupMenuEntries {
    internal static func forConnection(groups: [ConnectionGroup], noneTitle: String) -> [GroupMenuEntry] {
        entries(graph: LibraryGroupGraph(groups: groups), groups: groups, noneTitle: noneTitle, isEnabled: { _ in true })
    }

    internal static func forParent(groups: [ConnectionGroup], noneTitle: String) -> [GroupMenuEntry] {
        let graph = LibraryGroupGraph(groups: groups)
        return entries(graph: graph, groups: groups, noneTitle: noneTitle, isEnabled: { graph.canCreateSubgroup(under: $0) })
    }

    // A group can't sit inside its own subtree, and a parent that would push the subtree past the nesting cap is dimmed.
    internal static func forMoving(groupId: UUID, groups: [ConnectionGroup], noneTitle: String) -> [GroupMenuEntry] {
        let graph = LibraryGroupGraph(groups: groups)
        let subtree = graph.descendantIds(of: groupId).union([groupId])
        return entries(
            graph: graph,
            groups: groups,
            noneTitle: noneTitle,
            isOffered: { !subtree.contains($0) },
            isEnabled: { graph.canPlace(groupId, under: $0) }
        )
    }

    private static func entries(
        graph: LibraryGroupGraph,
        groups: [ConnectionGroup],
        noneTitle: String,
        isOffered: (UUID) -> Bool = { _ in true },
        isEnabled: (UUID) -> Bool
    ) -> [GroupMenuEntry] {
        let groupsById = Dictionary(groups.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let offered: [(group: ConnectionGroup, depth: Int)] = graph.flattened().compactMap { flat in
            guard let group = groupsById[flat.id], isOffered(group.id) else { return nil }
            return (group, flat.depth)
        }
        var result = [GroupMenuEntry(id: nil, title: noneTitle)]
        for (index, (group, depth)) in offered.enumerated() {
            result.append(GroupMenuEntry(
                id: group.id,
                title: group.name,
                indentationLevel: depth,
                color: group.color,
                iconName: group.iconName,
                isEnabled: isEnabled(group.id),
                hasSeparatorAbove: index == 0
            ))
        }
        return result
    }
}

// AppKit on purpose: a SwiftUI `Picker` lowers every option to a plain menu item and drops its indentation.
internal struct GroupPopUpButton: NSViewRepresentable {
    internal let entries: [GroupMenuEntry]
    @Binding internal var selection: UUID?
    internal let accessibilityLabel: String
    // A last item after a separator, as HIG Pop-up buttons places a Custom choice.
    internal var onNewGroup: (() -> Void)?

    private static let newGroupMarker = "new-group"

    internal func makeCoordinator() -> Coordinator {
        Coordinator(selection: $selection)
    }

    internal func makeNSView(context: Context) -> NSPopUpButton {
        let button = NSPopUpButton(frame: .zero, pullsDown: false)
        button.target = context.coordinator
        button.action = #selector(Coordinator.selectionChanged(_:))
        button.setCellAccessibilityLabel(accessibilityLabel)
        button.setContentHuggingPriority(.defaultHigh, for: .horizontal)
        return button
    }

    internal func updateNSView(_ button: NSPopUpButton, context: Context) {
        context.coordinator.selection = $selection
        context.coordinator.onNewGroup = onNewGroup
        let offersNewGroup = onNewGroup != nil
        guard context.coordinator.entries != entries || context.coordinator.offersNewGroup != offersNewGroup else {
            context.coordinator.select(selection, in: button)
            return
        }
        context.coordinator.entries = entries
        context.coordinator.offersNewGroup = offersNewGroup
        button.menu = Self.makeMenu(entries: entries, offersNewGroup: offersNewGroup)
        context.coordinator.select(selection, in: button)
    }

    private static func makeMenu(entries: [GroupMenuEntry], offersNewGroup: Bool) -> NSMenu {
        let menu = NSMenu()
        // The button owns the action, so automatic enabling would find no target and dim every item.
        menu.autoenablesItems = false
        for entry in entries {
            if entry.hasSeparatorAbove {
                menu.addItem(.separator())
            }
            let item = NSMenuItem(title: entry.title, action: nil, keyEquivalent: "")
            item.indentationLevel = entry.indentationLevel
            item.isEnabled = entry.isEnabled
            item.representedObject = entry.id
            if entry.id != nil {
                item.setInformativeImage(LibraryGlyph.groupNSImage(iconName: entry.iconName, color: entry.color))
            }
            menu.addItem(item)
        }
        if offersNewGroup {
            menu.addItem(.separator())
            let item = NSMenuItem(title: String(localized: "New Group…"), action: nil, keyEquivalent: "")
            item.representedObject = newGroupMarker
            menu.addItem(item)
        }
        return menu
    }

    @MainActor
    internal final class Coordinator: NSObject {
        internal var entries: [GroupMenuEntry] = []
        internal var offersNewGroup = false
        internal var onNewGroup: (() -> Void)?
        internal var selection: Binding<UUID?>

        internal init(selection: Binding<UUID?>) {
            self.selection = selection
        }

        internal func select(_ id: UUID?, in button: NSPopUpButton) {
            let match = button.menu?.items.first { ($0.representedObject as? UUID) == id }
                ?? button.menu?.items.first { $0.representedObject == nil && !$0.isSeparatorItem }
            guard let match, button.selectedItem !== match else { return }
            button.select(match)
        }

        @objc internal func selectionChanged(_ sender: NSPopUpButton) {
            if sender.selectedItem?.representedObject as? String == GroupPopUpButton.newGroupMarker {
                select(selection.wrappedValue, in: sender)
                onNewGroup?()
                return
            }
            selection.wrappedValue = sender.selectedItem?.representedObject as? UUID
        }
    }
}
