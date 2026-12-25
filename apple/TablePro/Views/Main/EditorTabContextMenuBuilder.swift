//
//  EditorTabContextMenuBuilder.swift
//  TablePro
//

import AppKit

// HIG Context menus: only what applies to the tab, in three groups (the tab, closing, moving).
@MainActor
internal enum EditorTabContextMenuBuilder {
    private struct Command {
        let title: String
        let action: () -> Void
    }

    internal static func menu(for tabId: UUID, commands: EditorTabCommands) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for (index, group) in groups(for: tabId, commands: commands).enumerated() {
            if index > 0 {
                menu.addItem(.separator())
            }
            for command in group {
                menu.addItem(ClosureMenuTarget.item(title: command.title, action: command.action))
            }
        }
        return menu
    }

    // The rotor lists the same commands the menu offers.
    internal static func accessibilityActions(
        for tabId: UUID,
        commands: EditorTabCommands
    ) -> [NSAccessibilityCustomAction] {
        groups(for: tabId, commands: commands).joined().map { command in
            let action = command.action
            return NSAccessibilityCustomAction(name: command.title) {
                action()
                return true
            }
        }
    }

    internal static func pinTitle(isPinned: Bool) -> String {
        isPinned ? String(localized: "Unpin Tab") : String(localized: "Pin Tab")
    }

    private static func groups(for tabId: UUID, commands: EditorTabCommands) -> [[Command]] {
        let isPinned = commands.isPinned(tabId)
        var tab: [Command] = []
        if commands.canKeepOpen(tabId) {
            tab.append(Command(title: String(localized: "Keep Tab Open")) { commands.keepOpen(tabId) })
        }
        tab.append(Command(title: pinTitle(isPinned: isPinned)) { commands.setPinned(tabId, !isPinned) })
        if commands.canRename(tabId) {
            tab.append(Command(title: String(localized: "Rename Tab")) { commands.beginRename(tabId) })
        }

        var closing = [Command(title: String(localized: "Close Tab")) { commands.close(tabId) }]
        if commands.canCloseOthers(tabId) {
            closing.append(Command(title: String(localized: "Close Other Tabs")) { commands.closeOthers(tabId) })
        }
        if commands.canCloseAll() {
            closing.append(Command(title: String(localized: "Close All Tabs")) { commands.closeAll() })
        }

        var moving: [Command] = []
        if commands.canMove(tabId, -1) {
            moving.append(Command(title: String(localized: "Move Tab Left")) { commands.moveBy(tabId, -1) })
        }
        if commands.canMove(tabId, 1) {
            moving.append(Command(title: String(localized: "Move Tab Right")) { commands.moveBy(tabId, 1) })
        }
        if commands.canTearOff(tabId) {
            moving.append(Command(title: String(localized: "Move Tab to New Window")) { commands.tearOff(tabId, nil) })
        }
        if commands.offersMoveToConnection(tabId), commands.canMoveToConnection(tabId) {
            moving.append(Command(title: String(localized: "Move Tab to Connection…")) { commands.moveToConnection(tabId) })
        }
        return [tab, closing, moving].filter { !$0.isEmpty }
    }
}
