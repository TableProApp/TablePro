//
//  ToolbarViewSwitcherItemTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

// NSToolbar validates only visible items, so an overflowed switcher held the view it last saw.
@MainActor
struct ToolbarViewSwitcherItemTests {
    private final class Tab {
        var state: ToolbarViewSwitcherState
        var picks: [ResultsViewMode] = []

        init(_ state: ToolbarViewSwitcherState) {
            self.state = state
        }
    }

    private let modes = ToolbarViewSwitcherState.baseModes(for: .table) ?? []
    private let item = ToolbarViewSwitcherItem(itemIdentifier: NSToolbarItem.Identifier("com.TablePro.tests.view"))

    private func state(selecting index: Int) -> ToolbarViewSwitcherState {
        ToolbarViewSwitcherState(modes: modes, selected: modes[index], isEnabled: true)
    }

    @Test("Opening the overflow menu checks the view the tab shows now")
    func openingTheMenuReadsTheTab() throws {
        try #require(modes.count >= 2)
        let tab = Tab(state(selecting: 0))
        item.stateProvider = { tab.state }
        item.validate()
        tab.state = state(selecting: 1)

        let menu = try #require(item.menuFormRepresentation?.submenu)
        menu.delegate?.menuNeedsUpdate?(menu)

        #expect(menu.items.map { $0.state } == modes.indices.map { $0 == 1 ? .on : .off })
    }

    @Test("Picking the view the switcher last saw reaches a tab that has since moved on")
    func pickingReadsTheTab() throws {
        try #require(modes.count >= 2)
        let tab = Tab(state(selecting: 0))
        item.stateProvider = { tab.state }
        item.onSelect = { tab.picks.append($0) }
        item.validate()
        tab.state = state(selecting: 1)

        let menu = try #require(item.menuFormRepresentation?.submenu)
        menu.performActionForItem(at: 0)

        #expect(tab.picks == [modes[0]])
    }

    // In the tabs role the cell is what assistive clients read, and it ignores a label set on the control.
    @Test("The switcher's tab group names itself on its cell")
    func tabGroupIsNamed() throws {
        let control = try #require(item.view as? NSSegmentedControl)
        #expect(control.cell?.accessibilityLabel() == "View")
    }
}
