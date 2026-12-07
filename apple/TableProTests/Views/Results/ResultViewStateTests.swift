//
//  ResultViewStateTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct ResultViewStateTests {
    @Test("A chart says why it has nothing to draw, in the order the reasons apply")
    func chartReasons() {
        #expect(ResultViewState.chart(hasRows: false, hasNumericColumn: true, hasPoints: true) == .noRows(.chart))
        #expect(ResultViewState.chart(hasRows: true, hasNumericColumn: false, hasPoints: nil) == .nothingToChart)
        #expect(ResultViewState.chart(hasRows: true, hasNumericColumn: true, hasPoints: false) == .noChartableValues)
        #expect(ResultViewState.chart(hasRows: true, hasNumericColumn: true, hasPoints: true) == nil)
        #expect(ResultViewState.chart(hasRows: true, hasNumericColumn: true, hasPoints: nil) == nil)
    }

    @Test("A map tells a result with no spatial column from one whose shapes could not be drawn")
    func mapReasons() {
        #expect(ResultViewState.map(hasRows: false, hasSpatialColumn: true, emptyReason: nil) == .noRows(.map))
        #expect(ResultViewState.map(hasRows: true, hasSpatialColumn: false, emptyReason: nil) == .noLocations)
        #expect(
            ResultViewState.map(hasRows: true, hasSpatialColumn: true, emptyReason: "Every value is null.")
                == .nothingToDraw(reason: "Every value is null.")
        )
        #expect(ResultViewState.map(hasRows: true, hasSpatialColumn: true, emptyReason: nil) == nil)
    }

    @Test("Every state with rows to look at offers Show Data; one with no result has nothing to show")
    func showDataIsOffered() {
        let action = ResultViewState.showData {}
        let offering: [ResultViewState] = [
            .noRows(.json), .nothingToChart, .noChartableValues, .noLocations, .nothingToDraw(reason: "x")
        ]
        for state in offering {
            let content = StatePaneContent(state.paneState(showData: action))
            #expect(content.primary?.identifier == "result-view-show-data", "\(state)")
        }
        #expect(StatePaneContent(ResultViewState.noResult(.json).paneState(showData: action)).primary == nil)
    }

    @Test("A chart with no numeric column says what it needs")
    func chartWording() {
        let content = StatePaneContent(ResultViewState.nothingToChart.paneState(showData: nil))
        #expect(content.kind == .unavailable)
        #expect(content.title == String(localized: "Nothing to Chart"))
        #expect(content.message == String(localized: "Charts need at least one numeric column."))
    }
}
