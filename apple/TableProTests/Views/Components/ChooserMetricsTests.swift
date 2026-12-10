import Foundation
@testable import TablePro
import Testing

struct ChooserMetricsTests {
    @Test("A chooser's list is as tall as its rows and headers, up to its visible cap")
    func heightFollowsTheRows() {
        let inset = ChooserMetrics.verticalInset * 2

        #expect(ChooserMetrics.height(rows: 0, headers: 0, visibleRows: 10) == inset)
        #expect(ChooserMetrics.height(rows: 1, headers: 0, visibleRows: 10) == ChooserMetrics.rowHeight + inset)
        #expect(ChooserMetrics.height(rows: 2, headers: 1, visibleRows: 10)
            == 2 * ChooserMetrics.rowHeight + ChooserMetrics.headerHeight + inset)
        #expect(ChooserMetrics.height(rows: 40, headers: 3, visibleRows: 10) == 10 * ChooserMetrics.rowHeight + inset)
    }
}
