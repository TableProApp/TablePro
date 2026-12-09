//
//  NoTabsOpenStateTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct NoTabsOpenStateTests {
    private final class Presses {
        var newQueryTab = 0
        var openTable = 0
    }

    private func content(_ keyboard: KeyboardSettings = .default, presses: Presses = Presses()) -> StatePaneContent {
        StatePaneContent(NoTabsOpenState.paneState(
            keyboard: keyboard,
            newQueryTab: { presses.newQueryTab += 1 },
            openTable: { presses.openTable += 1 }
        ))
    }

    @Test("No Tabs Open names the state and offers New Query Tab first, then Open Table")
    func offersTheTwoWaysIn() {
        let presses = Presses()
        let content = content(presses: presses)

        #expect(content.kind == .empty)
        #expect(content.title == "No Tabs Open")
        #expect(content.message == "Open a table from the sidebar or start a query.")
        #expect(content.actions.count == 2)
        #expect(content.primary?.identifier == "no-tabs-new-query-tab")
        #expect(content.secondary.map(\.identifier) == ["no-tabs-open-table"])

        content.primary?.perform()
        #expect(presses.newQueryTab == 1)
        #expect(presses.openTable == 0)
        content.secondary.first?.perform()
        #expect(presses.openTable == 1)
    }

    @Test("Each button names the key bound to its command")
    func buttonsNameTheBoundKeys() throws {
        let content = content()
        let newTab = try #require(KeyboardSettings.default.shortcut(for: .newTab))
        let openQuickly = try #require(KeyboardSettings.default.shortcut(for: .quickSwitcher))

        #expect(content.primary?.title == "New Query Tab (\(newTab.displayString))")
        #expect(content.secondary.first?.title == "Open Table… (\(openQuickly.displayString))")
    }

    @Test("A key rebound in Settings retitles the button")
    func reboundKeyRetitles() {
        var keyboard = KeyboardSettings.default
        let rebound = BoundKey.character("n", command: true, option: true)
        keyboard.setShortcut(rebound, for: .newTab)

        #expect(content(keyboard).primary?.title == "New Query Tab (\(rebound.displayString))")
    }

    @Test("A cleared key leaves the button its name alone")
    func clearedKeyDropsTheHint() {
        var keyboard = KeyboardSettings.default
        keyboard.clearShortcut(for: .newTab)
        keyboard.clearShortcut(for: .quickSwitcher)
        let content = content(keyboard)

        #expect(content.primary?.title == "New Query Tab")
        #expect(content.secondary.first?.title == "Open Table…")
    }
}
