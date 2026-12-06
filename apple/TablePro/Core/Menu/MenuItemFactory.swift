//
//  MenuItemFactory.swift
//  TablePro
//

import AppKit

// Every item leaves `target` nil so AppKit resolves it against the key window's responder chain and asks that responder whether it is enabled.
@MainActor
enum MenuItemFactory {
    // `MainMenuKeyEquivalentSync` finds the item again by this after the user rebinds.
    static func identifier(for action: ShortcutAction) -> NSUserInterfaceItemIdentifier {
        NSUserInterfaceItemIdentifier("shortcut.\(action.rawValue)")
    }

    static func identifier(for command: FixedCommand) -> NSUserInterfaceItemIdentifier {
        NSUserInterfaceItemIdentifier("command.\(command.rawValue)")
    }

    static func item(
        _ title: String,
        action: Selector?,
        target: AnyObject? = nil,
        keyEquivalent: String = "",
        modifiers: NSEvent.ModifierFlags = [],
        tag: Int = 0
    ) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: keyEquivalent)
        item.target = target
        item.keyEquivalentModifierMask = modifiers
        item.tag = tag
        return item
    }

    // Title and key come from the registry; `title` only seeds an item that validation renames before it shows.
    static func item(
        _ command: ShortcutAction,
        action: Selector?,
        keyboard: KeyboardSettings,
        title: String? = nil,
        target: AnyObject? = nil
    ) -> NSMenuItem {
        let item = item(title ?? command.menuTitle, action: action, target: target)
        item.identifier = identifier(for: command)
        apply(shortcut: command, keyboard: keyboard, to: item)
        return item
    }

    static func item(_ command: FixedCommand, action: Selector?, tag: Int = 0) -> NSMenuItem {
        let item = item(
            command.title,
            action: action,
            keyEquivalent: command.keyEquivalent,
            modifiers: command.modifiers,
            tag: tag
        )
        item.identifier = identifier(for: command)
        return item
    }

    // The equivalent is already what the current layout types for the bound key; AppKit's remap would show and match a different key.
    static func apply(shortcut: ShortcutAction, keyboard: KeyboardSettings, to item: NSMenuItem) {
        item.allowsAutomaticKeyEquivalentLocalization = false
        guard let resolved = keyboard.menuKeyEquivalent(for: shortcut) else {
            item.keyEquivalent = ""
            item.keyEquivalentModifierMask = []
            return
        }
        item.keyEquivalent = resolved.characters
        item.keyEquivalentModifierMask = resolved.modifiers
    }

    static func submenu(_ title: String, items: [NSMenuItem]) -> NSMenuItem {
        let container = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        let menu = NSMenu(title: title)
        for item in items {
            menu.addItem(item)
        }
        container.submenu = menu
        return container
    }

    static func menu(_ title: String, items: [NSMenuItem]) -> NSMenuItem {
        submenu(title, items: items)
    }

    static var separator: NSMenuItem {
        .separator()
    }
}
