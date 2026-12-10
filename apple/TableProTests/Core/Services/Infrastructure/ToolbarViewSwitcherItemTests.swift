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

    // The segments are symbols with no title, so the help tag is the only words a pointer finds; VoiceOver keeps the name.
    @Test("Each segment's help tag says what it shows, verb first, and VoiceOver keeps the view's name")
    func segmentsCarryVerbFirstHelpTags() throws {
        let control = try #require(item.view as? NSSegmentedControl)
        try #require(control.segmentCount == modes.count)
        for (index, mode) in modes.enumerated() {
            let tip = try #require(control.toolTip(forSegment: index))
            #expect(tip.hasPrefix(mode.helpTag))
            #expect(tip.hasPrefix(String(localized: "Show")))
            #expect(control.image(forSegment: index)?.accessibilityDescription == mode.displayName)
        }
    }

    @Test("Every view the switcher can offer has its own help tag")
    func everyModeHasAHelpTag() {
        let tags = ResultsViewMode.allCases.map(\.helpTag)
        #expect(Set(tags).count == ResultsViewMode.allCases.count)
        #expect(!tags.contains { $0.isEmpty })
    }
}
