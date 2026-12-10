//
//  ResultChartOptions.swift
//  TablePro
//

import Combine
import SwiftUI

// What the chart's options in the inspector edit and show: the tab's stored configuration, the columns this result
// offers, what the chart resolved them to, and what it has to say about the rows it drew. The chart writes the facts,
// the inspector the choices.
@MainActor
final class ResultChartOptionsModel: ObservableObject {
    @Published private(set) var configuration = ResultChartConfiguration()
    @Published private(set) var columns: [ResultChartColumn] = []
    @Published private(set) var resolved: ResultChartConfiguration.Resolved?
    @Published private(set) var notices: [String] = []

    var write: (ResultChartConfiguration) -> Void = { _ in }

    func show(configuration: ResultChartConfiguration, columns: [ResultChartColumn], resolved: ResultChartConfiguration.Resolved?) {
        if self.configuration != configuration { self.configuration = configuration }
        if self.columns != columns { self.columns = columns }
        if self.resolved != resolved { self.resolved = resolved }
    }

    func show(projection: ResultChartProjection?) {
        let notices = projection.map(ResultChartOptions.notices(for:)) ?? []
        if self.notices != notices { self.notices = notices }
    }

    func update(_ change: (inout ResultChartConfiguration) -> Void) {
        var next = configuration
        change(&next)
        guard next != configuration else { return }
        configuration = next
        write(next)
    }
}

// Compared by identity, as the other inspector sources are.
struct ResultChartInspectorSource: Equatable {
    let model: ResultChartOptionsModel

    static func == (lhs: ResultChartInspectorSource, rhs: ResultChartInspectorSource) -> Bool {
        lhs.model === rhs.model
    }
}

enum ResultChartOptions {
    // What the chart itself has to say. The row count and the controls that load more rows belong to the status bar.
    static func notices(for projection: ResultChartProjection) -> [String] {
        var notices = projection.limits.map { noticeText(for: $0, loadedRowCount: projection.loadedRowCount) }
        if projection.skippedRowCount > 0 {
            notices.append(String(format: String(localized: "%d skipped"), projection.skippedRowCount))
        }
        return notices
    }

    static func noticeText(for limit: ResultChartProjection.Limit, loadedRowCount: Int) -> String {
        switch limit {
        case .points(let limit):
            return String(
                format: String(localized: "Showing the first %1$@ points of %2$@ loaded rows"),
                grouped(limit),
                grouped(loadedRowCount)
            )
        case .series(let limit):
            return String(format: String(localized: "Showing the first %@ series"), grouped(limit))
        case .facets(let limit):
            return String(format: String(localized: "Showing the first %@ facets"), grouped(limit))
        case .inspectedRows(let limit):
            return String(
                format: String(localized: "Charting the first %1$@ of %2$@ loaded rows"),
                grouped(limit),
                grouped(loadedRowCount)
            )
        }
    }

    static var dataScope: String {
        String(localized: "Charts draw the rows the result has loaded. Selection, Find, hidden columns and filters do not change them.")
    }

    static func tiles() -> [ChoiceTile<ResultChartType>] {
        ResultChartType.allCases.map { type in
            ChoiceTile(
                value: type,
                symbol: type.systemImage,
                title: type.displayName,
                detail: type.detail,
                identifier: "result-chart-type-\(type.rawValue)"
            )
        }
    }

    private static func grouped(_ value: Int) -> String {
        value.formatted(.number.grouping(.automatic))
    }
}

private extension ResultChartType {
    var detail: String {
        switch self {
        case .bar: String(localized: "Compares values across categories.")
        case .line: String(localized: "Shows a trend over an ordered axis.")
        case .area: String(localized: "Shows a trend and the total under it.")
        case .scatter: String(localized: "Plots each row as a point.")
        }
    }
}

// The chart's options where every view keeps its settings (decisions D-31: no second toolbar over the chart).
struct ResultChartInspectorView: View {
    @ObservedObject var model: ResultChartOptionsModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                InspectorInfoSection(title: String(localized: "Chart Type")) {
                    ChoiceTiles(
                        label: String(localized: "Chart Type"),
                        tiles: ResultChartOptions.tiles(),
                        selection: Binding(
                            get: { model.configuration.chartType },
                            set: { type in model.update { $0.chartType = type } }
                        )
                    )
                }
                InspectorInfoSection(title: String(localized: "Axes")) {
                    axisPickers
                }
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(Array(model.notices.enumerated()), id: \.offset) { _, notice in
                        Text(notice)
                    }
                    Text(ResultChartOptions.dataScope)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("result-chart-data-scope")
            }
            .padding(.horizontal, InspectorMetrics.horizontalInset)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("result-chart-options")
    }

    private var axisPickers: some View {
        let columns = model.columns
        let resolved = model.resolved
        return VStack(alignment: .leading, spacing: 8) {
            ResultChartAxisPicker(
                title: String(localized: "X Axis"),
                selection: binding(\.xColumn, shown: resolved.map { $0.xColumn?.id }),
                columns: columns.filter { $0.xAxisKind != nil },
                noneLabel: String(localized: "Row Number"),
                allowsNone: true,
                accessibilityIdentifier: "result-chart-x-picker"
            )
            ResultChartAxisPicker(
                title: String(localized: "Y Axis"),
                selection: binding(\.yColumn, shown: resolved.map { Optional($0.yColumn.id) }),
                columns: columns.filter(\.supportsY),
                noneLabel: String(localized: "Choose Column"),
                allowsNone: false,
                accessibilityIdentifier: "result-chart-y-picker"
            )
            ResultChartAxisPicker(
                title: String(localized: "Series"),
                selection: binding(\.seriesColumn, shown: resolved.map { $0.seriesColumn?.id }),
                columns: columns.filter(\.supportsSeries),
                noneLabel: String(localized: "None"),
                allowsNone: true,
                accessibilityIdentifier: "result-chart-series-picker"
            )
            ResultChartAxisPicker(
                title: String(localized: "Facet"),
                selection: binding(\.facetColumn, shown: resolved.map { $0.facetColumn?.id }),
                columns: columns.filter(\.supportsSeries),
                noneLabel: String(localized: "None"),
                allowsNone: true,
                accessibilityIdentifier: "result-chart-facet-picker"
            )
            .help(String(localized: "Draws one chart for each value of this column."))
        }
    }

    // The pickers show what the chart plots, the resolved column, and write the stored choice.
    private func binding(
        _ keyPath: WritableKeyPath<ResultChartConfiguration, ResultChartColumnID?>,
        shown: ResultChartColumnID??
    ) -> Binding<ResultChartColumnID?> {
        Binding(
            get: { shown ?? model.configuration[keyPath: keyPath] },
            set: { value in model.update { $0[keyPath: keyPath] = value } }
        )
    }
}
