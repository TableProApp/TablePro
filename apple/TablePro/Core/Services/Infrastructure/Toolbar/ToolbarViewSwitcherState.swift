//
//  ToolbarViewSwitcherState.swift
//  TablePro
//

import Foundation

// The toolbar's view switcher: the segments the selected tab offers, which one is on, and whether it can switch.
internal struct ToolbarViewSwitcherState: Equatable {
    internal let modes: [ResultsViewMode]
    internal let selected: ResultsViewMode?
    internal let isEnabled: Bool

    internal static let empty = ToolbarViewSwitcherState(modes: [], selected: nil, isEnabled: false)

    // Same answer as View > Result View: browse mode, and only the modes the tab offers now. A tab with no result yet
    // keeps the segments its kind brings, dimmed, so the first run does not reflow the titlebar.
    internal static func resolve(
        tabKind: TabType?,
        contentMode: ConnectionWorkspaceContentMode,
        availableModes: [ResultsViewMode],
        selected: ResultsViewMode?
    ) -> ToolbarViewSwitcherState {
        guard contentMode == .browse, let baseModes = baseModes(for: tabKind) else { return .empty }
        guard !availableModes.isEmpty else {
            return ToolbarViewSwitcherState(modes: baseModes, selected: nil, isEnabled: false)
        }
        return ToolbarViewSwitcherState(
            modes: availableModes,
            selected: ResultsModeAvailability.reconcile(selected ?? .data, availableModes: availableModes),
            isEnabled: true
        )
    }

    // Nil for a tab kind that has no result views at all.
    internal static func baseModes(for tabKind: TabType?) -> [ResultsViewMode]? {
        switch tabKind {
        case .table?:
            [.data, .structure, .json, .chart]
        case .query?:
            [.data, .json, .chart]
        case .createTable?, .erDiagram?, .serverDashboard?, .usersRoles?, .insights?, .tableHealth?, .objectSource?,
             .versionHistory?, .tableListing?, .routineDebug?, .liveMessages?, nil:
            nil
        }
    }
}
