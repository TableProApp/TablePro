import Foundation
@testable import TablePro
import Testing

struct DashboardTileLayoutTests {
    private typealias Placement = DashboardTileGrid.Placement

    @Test("The grid has as many columns as the adaptive grid fitted, and never fewer than one")
    func columnCount() {
        #expect(DashboardTileGrid.columnCount(forWidth: 0) == 1)
        #expect(DashboardTileGrid.columnCount(forWidth: 449) == 1)
        #expect(DashboardTileGrid.columnCount(forWidth: 450) == 2)
        #expect(DashboardTileGrid.columnCount(forWidth: 909) == 3)
        #expect(DashboardTileGrid.columnCount(forWidth: 910) == 4)
        #expect(DashboardTileGrid.columnCount(forWidth: .infinity) == 1)
    }

    @Test("Small tiles fill a row, then wrap")
    func smallTilesWrap() {
        let placements = DashboardTileGrid.placements(of: [.small, .small, .small, .small], columns: 3)
        #expect(placements == [
            Placement(column: 0, row: 0, columns: 1, rows: 1),
            Placement(column: 1, row: 0, columns: 1, rows: 1),
            Placement(column: 2, row: 0, columns: 1, rows: 1),
            Placement(column: 0, row: 1, columns: 1, rows: 1),
        ])
    }

    @Test("A Large tile takes two columns and two rows, and the tiles after it go around it")
    func largeTileSpans() {
        let placements = DashboardTileGrid.placements(of: [.small, .large, .small, .small, .small], columns: 4)
        #expect(placements == [
            Placement(column: 0, row: 0, columns: 1, rows: 1),
            Placement(column: 1, row: 0, columns: 2, rows: 2),
            Placement(column: 3, row: 0, columns: 1, rows: 1),
            Placement(column: 0, row: 1, columns: 1, rows: 1),
            Placement(column: 3, row: 1, columns: 1, rows: 1),
        ])
        #expect(DashboardTileGrid.height(of: placements) == 2 * DashboardTileGrid.rowHeight + DashboardTileGrid.spacing)
    }

    @Test("A later tile never moves ahead of an earlier one into a hole")
    func noBackfill() {
        let placements = DashboardTileGrid.placements(of: [.medium, .medium, .small], columns: 3)
        #expect(placements == [
            Placement(column: 0, row: 0, columns: 2, rows: 1),
            Placement(column: 0, row: 1, columns: 2, rows: 1),
            Placement(column: 2, row: 1, columns: 1, rows: 1),
        ])
    }

    @Test("A tile wider than the grid takes every column and keeps its height")
    func wideTileClamps() {
        let placements = DashboardTileGrid.placements(of: [.extraLarge, .small], columns: 2)
        #expect(placements == [
            Placement(column: 0, row: 0, columns: 2, rows: 2),
            Placement(column: 0, row: 2, columns: 1, rows: 1),
        ])
    }

    @Test("No tiles take no height")
    func empty() {
        #expect(DashboardTileGrid.height(of: DashboardTileGrid.placements(of: [], columns: 3)) == 0)
    }

    // MARK: - Rows a table tile shows

    private func fit(height: CGFloat, scroller: CGFloat = 0) -> DashboardTileTableFit {
        DashboardTileTableFit(height: height, lineHeight: 15, noticeHeight: 13, scrollerHeight: scroller)
    }

    // Padding 8, header 15, then 17 a row.
    private func tableHeight(rows: Int) -> CGFloat {
        8 + 15 + CGFloat(rows) * 17
    }

    @Test("Nothing is cut before the tile is measured")
    func unmeasured() {
        #expect(DashboardTileTableFit().rowCount(kept: 9, isComplete: true) == nil)
    }

    @Test("Every row shows, with no row count, when they all fit")
    func allRowsFit() {
        #expect(fit(height: tableHeight(rows: 5)).rowCount(kept: 5, isComplete: true) == 5)
        #expect(fit(height: tableHeight(rows: 5) - 0.4).rowCount(kept: 5, isComplete: true) == 5)
    }

    @Test("Rows that do not all fit leave room for the row count under them")
    func countReservesItsLine() {
        let height = tableHeight(rows: 5)
        #expect(fit(height: height).rowCount(kept: 6, isComplete: true) == 4)
        #expect(fit(height: height + 17).rowCount(kept: 6, isComplete: true) == 6)
        #expect(fit(height: height + 17).rowCount(kept: 7, isComplete: true) == 5)
    }

    @Test("A fetch that stopped early always leaves room for its row count")
    func truncatedReservesItsLine() {
        #expect(fit(height: tableHeight(rows: 5)).rowCount(kept: 5, isComplete: false) == 4)
    }

    @Test("A legacy scroller's height is held back")
    func legacyScroller() {
        #expect(fit(height: tableHeight(rows: 5) + 15, scroller: 15).rowCount(kept: 5, isComplete: true) == 5)
        #expect(fit(height: tableHeight(rows: 5), scroller: 15).rowCount(kept: 5, isComplete: true) == 3)
    }

    @Test("A tile too short for any row still shows one")
    func atLeastOneRow() {
        #expect(fit(height: 20).rowCount(kept: 5, isComplete: true) == 1)
    }
}
