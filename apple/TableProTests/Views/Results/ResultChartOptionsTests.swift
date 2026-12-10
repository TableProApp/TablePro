//
//  ResultChartOptionsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct ResultChartOptionsTests {
    // The counts are grouped for readability, and the separator is the reader's, so the expectation is built the
    // same way rather than hard-coding a comma that only holds in some regions.
    @Test("A cap is reported as what is shown, not as a failure")
    func capsReadAsPartialResults() {
        func grouped(_ value: Int) -> String { value.formatted(.number.grouping(.automatic)) }

        #expect(
            ResultChartOptions.noticeText(for: .points(limit: 2_000), loadedRowCount: 8_431)
                == "Showing the first \(grouped(2_000)) points of \(grouped(8_431)) loaded rows"
        )
        #expect(
            ResultChartOptions.noticeText(for: .series(limit: 20), loadedRowCount: 100)
                == "Showing the first \(grouped(20)) series"
        )
        #expect(
            ResultChartOptions.noticeText(for: .facets(limit: 12), loadedRowCount: 100)
                == "Showing the first \(grouped(12)) facets"
        )
        #expect(
            ResultChartOptions.noticeText(for: .inspectedRows(limit: 50_000), loadedRowCount: 90_000)
                == "Charting the first \(grouped(50_000)) of \(grouped(90_000)) loaded rows"
        )
    }

    @Test("A stored column this result lacks shows as the pop-up's none item")
    func missingSelectionShowsNone() {
        let columns = ResultChartColumn.columns(in: TableRows.from(
            queryRows: [],
            columns: ["name"],
            columnTypes: [.text(rawType: nil)]
        ))
        let stored = ResultChartColumnID(name: "revenue", occurrence: 1)

        #expect(ResultChartAxisPicker.shownSelection(stored, in: columns) == nil)
        #expect(ResultChartAxisPicker.shownSelection(stored, in: []) == nil)
        #expect(ResultChartAxisPicker.shownSelection(columns[0].id, in: columns) == columns[0].id)
    }

    @Test("A choice in the inspector writes the tab's configuration once, and the same choice writes nothing")
    func updateWritesTheConfiguration() {
        let model = ResultChartOptionsModel()
        var written: [ResultChartConfiguration] = []
        model.write = { written.append($0) }

        model.update { $0.chartType = .line }
        model.update { $0.chartType = .line }

        #expect(written.count == 1)
        #expect(written.first?.chartType == .line)
        #expect(model.configuration.chartType == .line)
    }

    @Test("The chart's facts reach the options as it resolves and draws them")
    func showsWhatTheChartResolved() {
        let model = ResultChartOptionsModel()
        let columns = ResultChartColumn.columns(in: TableRows.from(
            queryRows: [],
            columns: ["day", "amount"],
            columnTypes: [.date(rawType: nil), .decimal(rawType: nil)]
        ))
        let configuration = ResultChartConfiguration(chartType: .bar)
        model.show(configuration: configuration, columns: columns, resolved: configuration.resolved(in: columns))
        model.show(projection: ResultChartProjection(
            points: [],
            xAxisKind: .category,
            limits: [.series(limit: 20)],
            loadedRowCount: 40,
            skippedRowCount: 2,
            xAxisLabel: "day",
            yAxisLabel: "amount",
            seriesLabel: nil
        ))

        #expect(model.columns.count == 2)
        #expect(model.resolved?.yColumn.displayName == "amount")
        #expect(model.notices.count == 2)
    }

    @Test("Each chart type is offered as a tile with a symbol and a line of detail")
    func tiles() {
        let tiles = ResultChartOptions.tiles()
        #expect(tiles.map(\.value) == ResultChartType.allCases)
        #expect(tiles.allSatisfy { !$0.detail.isEmpty && !$0.symbol.isEmpty })
    }
}
