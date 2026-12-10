//
//  DataGridDataMenuTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct DataGridDataMenuTests {
    private func item(_ action: Selector) -> NSMenuItem {
        NSMenuItem(title: "", action: action, keyEquivalent: "")
    }

    @Test("Data > Sort Ascending sorts by the active cell's column and checks itself")
    func sortsByTheActiveColumn() throws {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        defer { grid.close() }
        grid.model.selectCell(GridCoord(row: 0, displayColumn: 1))
        let ascending = item(#selector(GridSortCommandResponding.sortAscendingByActiveColumn(_:)))
        let clear = item(#selector(GridSortCommandResponding.clearSortFromDataMenu(_:)))
        #expect(grid.controller.validateMenuItem(ascending))
        #expect(!grid.controller.validateMenuItem(clear))

        grid.controller.sortAscendingByActiveColumn(nil)

        let sort = try #require(grid.model.store.sortState.columns.first)
        #expect(sort.columnName == "name")
        #expect(sort.direction == .ascending)
        #expect(grid.model.store.sortState.source == .user)
        #expect(grid.controller.validateMenuItem(ascending))
        #expect(ascending.state == .on)
        #expect(grid.controller.validateMenuItem(clear))

        grid.controller.clearSortFromDataMenu(nil)
        #expect(!grid.model.store.sortState.isSorting)
    }

    @Test("A row selection names no column, and a grid that cannot sort dims the items")
    func sortNeedsAColumnTheGridCanSort() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        defer { grid.close() }
        let descending = item(#selector(GridSortCommandResponding.sortDescendingByActiveColumn(_:)))
        grid.model.selectRows([.existing(1)])
        #expect(!grid.controller.validateMenuItem(descending))

        var configuration = DataGridConfiguration()
        configuration.supportsColumnSort = false
        let unsortable = HostedDataGrid(rows: GridFixtureRows.people, configuration: configuration)
        defer { unsortable.close() }
        unsortable.model.selectCell(GridCoord(row: 0, displayColumn: 0))
        #expect(!unsortable.controller.validateMenuItem(descending))
    }

    // The pending changes bar comes up under the grid with a new row, which used to land behind it.
    @Test("A grid that loses height at its bottom keeps the active row that was in view")
    func shrinkingKeepsTheActiveRowInView() throws {
        let grid = HostedDataGrid(rows: GridFixtureRows.wide(), size: NSSize(width: 800, height: 400))
        defer { grid.close() }
        let clip = grid.mainScrollView.contentView
        let visible = grid.main.rows(in: clip.bounds)
        let lastInView = visible.location + visible.length - 2
        grid.model.selectCell(GridCoord(row: lastInView, displayColumn: 0))
        let before = grid.main.rect(ofRow: lastInView)
        try #require(before.maxY <= clip.bounds.maxY)

        grid.window.setContentSize(NSSize(width: 800, height: 300))
        grid.layout()

        let after = grid.main.rect(ofRow: lastInView)
        #expect(after.maxY <= clip.bounds.maxY + 0.5)
        #expect(after.minY >= clip.bounds.minY)
    }

    @Test("An active row already out of view is not brought back by a smaller grid")
    func shrinkingLeavesARowOutOfViewAlone() {
        let grid = HostedDataGrid(rows: GridFixtureRows.wide(), size: NSSize(width: 800, height: 400))
        defer { grid.close() }
        let clip = grid.mainScrollView.contentView
        grid.model.selectCell(GridCoord(row: 70, displayColumn: 0))
        let origin = clip.bounds.origin.y

        grid.window.setContentSize(NSSize(width: 800, height: 300))
        grid.layout()

        #expect(clip.bounds.origin.y == origin)
    }
}
