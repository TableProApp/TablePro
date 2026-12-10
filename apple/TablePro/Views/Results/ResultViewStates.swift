//
//  ResultViewStates.swift
//  TablePro
//

import Foundation

// What JSON, Chart and Map show in place of their content, resolved apart from the views so each reason and its
// wording is testable. Every state offers Show Data, the grid that has the rows to look at instead.
enum ResultViewState: Equatable {
    case noResult(ResultsViewMode)
    case noRows(ResultsViewMode)
    case nothingToChart
    case noChartableValues
    case noLocations
    case nothingToDraw(reason: String)

    static func chart(hasRows: Bool, hasNumericColumn: Bool, hasPoints: Bool?) -> ResultViewState? {
        guard hasRows else { return .noRows(.chart) }
        guard hasNumericColumn else { return .nothingToChart }
        guard let hasPoints else { return nil }
        return hasPoints ? nil : .noChartableValues
    }

    static func map(hasRows: Bool, hasSpatialColumn: Bool, emptyReason: String?) -> ResultViewState? {
        guard hasRows else { return .noRows(.map) }
        guard hasSpatialColumn else { return .noLocations }
        return emptyReason.map { .nothingToDraw(reason: $0) }
    }

    func paneState(showData: PaneAction?) -> PaneState {
        switch self {
        case .noResult(let mode):
            return .empty(PaneState.Empty(
                title: String(localized: "No Result"),
                message: String(localized: "Run a query to see its rows here."),
                systemImage: Self.symbol(for: mode)
            ))
        case .noRows(let mode):
            return .empty(PaneState.Empty(
                title: String(localized: "No Rows"),
                message: String(localized: "The result has no rows."),
                systemImage: Self.symbol(for: mode),
                primary: showData
            ))
        case .nothingToChart:
            return .unavailable(PaneState.Unavailable(
                title: String(localized: "Nothing to Chart"),
                message: String(localized: "Charts need at least one numeric column."),
                systemImage: "chart.bar.xaxis",
                action: showData
            ))
        case .noChartableValues:
            return .unavailable(PaneState.Unavailable(
                title: String(localized: "Nothing to Chart"),
                message: String(localized: "The chosen axes hold only null, binary or invalid values."),
                systemImage: "chart.bar.xaxis",
                action: showData
            ))
        case .noLocations:
            return .unavailable(PaneState.Unavailable(
                title: String(localized: "No Locations"),
                message: String(localized: "This result has no geometry or geography column."),
                systemImage: "map",
                action: showData
            ))
        case .nothingToDraw(let reason):
            return .unavailable(PaneState.Unavailable(
                title: String(localized: "No Locations"),
                message: reason,
                systemImage: "map",
                action: showData
            ))
        }
    }

    static func showData(_ perform: @escaping @MainActor () -> Void) -> PaneAction {
        PaneAction(String(localized: "Show Data"), identifier: "result-view-show-data", perform: perform)
    }

    private static func symbol(for mode: ResultsViewMode) -> String {
        switch mode {
        case .map: "map"
        case .json: "curlybraces"
        case .chart: "chart.bar.xaxis"
        case .data, .structure, .output: "tablecells"
        }
    }
}
