//
//  ResultsModeAvailability.swift
//  TablePro
//

import Foundation

// Which result modes a tab can offer, decided once for the toolbar switcher and View > Result View.
enum ResultsModeAvailability {
    // Chart explains itself inside the view when no column is numeric. Map and Output are gated on what the result holds,
    // because a segment on every result for a pane that is almost never there is permanent chrome.
    static func modes(
        tabType: TabType?,
        hasTableName: Bool,
        hasColumns: Bool,
        hasSpatialColumn: Bool = false,
        hasServerOutput: Bool = false
    ) -> [ResultsViewMode] {
        guard let tabType else { return [] }
        if tabType == .table, hasTableName {
            return [.data, .structure, .json, .chart] + (hasSpatialColumn ? [.map] : [])
        }
        guard hasColumns else { return [] }
        return [.data, .json, .chart] + (hasSpatialColumn ? [.map] : []) + (hasServerOutput ? [.output] : [])
    }

    // A mode that leaves the offered set takes its segment and menu item with it, which stranded a tab for good when the
    // next statement returned no columns.
    static func reconcile(_ mode: ResultsViewMode, availableModes: [ResultsViewMode]) -> ResultsViewMode {
        guard !availableModes.isEmpty else { return .data }
        return availableModes.contains(mode) ? mode : .data
    }
}

extension ResultsViewMode {
    // JSON stays untranslated: it names a format, not a part of the interface.
    var displayName: String {
        switch self {
        case .data:
            return String(localized: "Data")
        case .structure:
            return String(localized: "Structure")
        case .json:
            return "JSON"
        case .chart:
            return String(localized: "Chart")
        case .map:
            return String(localized: "Map")
        case .output:
            return String(localized: "Output")
        }
    }

    // The view switcher's segments are symbols, so their help tag says what each shows, verb first.
    var helpTag: String {
        switch self {
        case .data:
            return String(localized: "Show the rows")
        case .structure:
            return String(localized: "Show the columns, indexes and keys")
        case .json:
            return String(localized: "Show the rows as JSON")
        case .chart:
            return String(localized: "Show the rows as a chart")
        case .map:
            return String(localized: "Show the rows on a map")
        case .output:
            return String(localized: "Show what the server printed")
        }
    }

    var symbolName: String {
        switch self {
        case .data:
            return "tablecells"
        case .structure:
            return "list.bullet.rectangle"
        case .json:
            return "curlybraces"
        case .chart:
            return "chart.bar.xaxis"
        case .map:
            return "map"
        case .output:
            return "text.bubble"
        }
    }

    var shortcutAction: ShortcutAction {
        switch self {
        case .data:
            return .showDataView
        case .structure:
            return .showStructureView
        case .json:
            return .showJSONView
        case .chart:
            return .showChartView
        case .map:
            return .showMapView
        case .output:
            return .showOutputView
        }
    }
}
