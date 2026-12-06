//
//  ToolbarViewSwitcherStateTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ToolbarViewSwitcherStateTests {
    @Test("A table offers its four views, a query three, every other kind none", arguments: [
        TabType.query, .table, .createTable, .erDiagram, .serverDashboard, .usersRoles, .insights, .tableHealth,
        .objectSource, .versionHistory, .tableListing, .routineDebug, .liveMessages,
    ])
    func baseModesFollowTheTabKind(tabKind: TabType) {
        switch tabKind {
        case .table:
            #expect(ToolbarViewSwitcherState.baseModes(for: tabKind) == [.data, .structure, .json, .chart])
        case .query:
            #expect(ToolbarViewSwitcherState.baseModes(for: tabKind) == [.data, .json, .chart])
        default:
            #expect(ToolbarViewSwitcherState.baseModes(for: tabKind) == nil)
        }
    }

    @Test("Only the views the result offers now are segments, with the tab's mode selected")
    func segmentsFollowTheResult() {
        let state = ToolbarViewSwitcherState.resolve(
            tabKind: .query,
            contentMode: .browse,
            availableModes: [.data, .json, .chart, .map],
            selected: .map
        )
        #expect(state.modes == [.data, .json, .chart, .map])
        #expect(state.selected == .map)
        #expect(state.isEnabled)
    }

    // A mode that left the offered set strands the tab with nothing selected, so it falls back to Data.
    @Test("A selected view the result no longer offers falls back to Data")
    func selectionReconciles() {
        let state = ToolbarViewSwitcherState.resolve(
            tabKind: .query,
            contentMode: .browse,
            availableModes: [.data, .json, .chart],
            selected: .map
        )
        #expect(state.selected == .data)
    }

    // The first run must not reflow the titlebar, so a tab with no result keeps its kind's segments, dimmed.
    @Test("A tab with no result yet keeps its kind's segments, dimmed")
    func noResultKeepsTheBaseSegments() {
        let state = ToolbarViewSwitcherState.resolve(tabKind: .table, contentMode: .browse, availableModes: [], selected: .data)
        #expect(state.modes == [.data, .structure, .json, .chart])
        #expect(state.selected == nil)
        #expect(!state.isEnabled)
    }

    @Test("Agent mode and tab kinds without result views offer nothing")
    func nothingToSwitch() {
        #expect(
            ToolbarViewSwitcherState.resolve(tabKind: .table, contentMode: .agent, availableModes: [.data], selected: .data)
                == .empty
        )
        #expect(
            ToolbarViewSwitcherState.resolve(tabKind: .erDiagram, contentMode: .browse, availableModes: [.data], selected: nil)
                == .empty
        )
        #expect(ToolbarViewSwitcherState.resolve(tabKind: nil, contentMode: .browse, availableModes: [], selected: nil) == .empty)
    }

    @Test("Option-Command-1 to 6 pick the views in segment order")
    func shortcutsFollowTheSegmentOrder() {
        let modes: [ResultsViewMode] = [.data, .structure, .json, .chart, .map, .output]
        for (index, mode) in modes.enumerated() {
            #expect(
                KeyboardSettings.defaultShortcuts[mode.shortcutAction]
                    == BoundKey.character(Character(String(index + 1)), command: true, option: true),
                "\(mode.rawValue)"
            )
        }
        let actions = Set(modes.map { $0.shortcutAction })
        #expect(actions.count == modes.count)
    }

    @Test("No other default shortcut takes Option-Command-1 to 6")
    func viewShortcutsAreUnclaimed() {
        let views = Set(ResultsViewMode.allCases.map(\.shortcutAction))
        let taken = KeyboardSettings.defaultShortcuts.filter { !views.contains($0.key) }.map(\.value)
        for index in 1...6 {
            let combo = BoundKey.character(Character(String(index)), command: true, option: true)
            #expect(!taken.contains(combo), "Option-Command-\(index) is claimed twice")
        }
    }

    @Test("Every view has a symbol for its segment")
    func everyViewHasASymbol() {
        for mode in ResultsViewMode.allCases {
            #expect(!mode.symbolName.isEmpty, "\(mode.rawValue)")
        }
    }
}
