//
//  FocusCommandMenuTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
private func focusSubmenu() throws -> NSMenu {
    let navigate = try #require(
        MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
            .items
            .first { $0.title == NavigateMenuBuilder.title }?
            .submenu
    )
    return try #require(navigate.items.first { $0.title == String(localized: "Focus") }?.submenu)
}

@MainActor
struct FocusCommandMenuTests {
    // A focus command with only a key combination is one a keyboard user cannot discover (#2904).
    @Test("Every pane a keyboard user works in has a Focus command")
    func everyPaneHasAFocusCommand() throws {
        let titles = try focusSubmenu().items.map(\.title)

        #expect(titles == [
            String(localized: "Focus Connections"),
            String(localized: "Focus Sidebar Filter"),
            String(localized: "Focus Object List"),
            String(localized: "Focus Editor"),
            String(localized: "Focus Results"),
            String(localized: "Focus Inspector"),
            String(localized: "Focus Assistant"),
        ])
    }

    @Test("Each Focus command carries its own shortcut and no target")
    func eachCommandIsBoundAndUntargeted() throws {
        let items = try focusSubmenu().items

        #expect(items.count == Self.family.count)
        for (item, action) in zip(items, Self.family) {
            let expected = try #require(KeyboardSettings.defaultShortcuts[action])
            #expect(item.keyEquivalentModifierMask == expected.modifierFlags, "\(action.rawValue)")
            #expect(item.target == nil, "\(action.rawValue)")
            #expect(item.identifier == MenuItemFactory.identifier(for: action), "\(action.rawValue)")
        }
    }

    // Learn one and you have learned the rest; Focus Sidebar Filter had the combination first.
    @Test("The Focus family shares the modifier the app already uses for it")
    func theFamilySharesOneModifier() throws {
        let expected: [ShortcutAction: Character] = [
            .focusConnections: "0", .focusSidebarSearch: "f", .focusObjectList: "l", .focusEditor: "e",
            .focusResults: "r", .focusInspector: "i", .focusAssistant: "a",
        ]

        for action in Self.family {
            let character = try #require(expected[action])
            #expect(
                KeyboardSettings.defaultShortcuts[action]
                    == .character(character, command: true, option: true, control: true),
                "\(action.rawValue)"
            )
        }
    }

    private static let family: [ShortcutAction] = [
        .focusConnections, .focusSidebarSearch, .focusObjectList, .focusEditor,
        .focusResults, .focusInspector, .focusAssistant,
    ]
}
