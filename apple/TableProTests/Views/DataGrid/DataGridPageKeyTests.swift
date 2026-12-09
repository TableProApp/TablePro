//
//  DataGridPageKeyTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
private final class KeyRecordingView: NSView {
    var keyDowns = 0

    override func keyDown(with event: NSEvent) { keyDowns += 1 }
}

@MainActor
struct DataGridPageKeyTests {
    private func makeGrid() -> HostedDataGrid {
        let grid = HostedDataGrid(rows: GridFixtureRows.wide(rows: 300, columns: 4), size: NSSize(width: 500, height: 300))
        grid.focus()
        return grid
    }

    private func pressPage(_ grid: HostedDataGrid, down: Bool, modifiers: NSEvent.ModifierFlags = []) throws {
        let key = try #require(UnicodeScalar(down ? NSPageDownFunctionKey : NSPageUpFunctionKey))
        let code = down ? KeyCode.pageDown : KeyCode.pageUp
        try #require(grid.press(String(Character(key)), keyCode: code.rawValue, modifiers: modifiers.union(.function)))
    }

    private func offset(_ grid: HostedDataGrid) -> CGFloat {
        grid.mainScrollView.contentView.bounds.origin.y + grid.controller.headerInset
    }

    // What NSScrollView.pageDown(_:) moves: the clip less its insets and the overlap it keeps.
    private func page(_ grid: HostedDataGrid) -> CGFloat {
        let scrollView = grid.mainScrollView
        let insets = scrollView.contentView.contentInsets
        return scrollView.contentView.bounds.height - insets.top - insets.bottom - scrollView.verticalPageScroll
    }

    @Test("Page Down scrolls the grid one page and keeps the selection")
    func pageDownScrollsAPage() throws {
        let grid = makeGrid()
        defer { grid.close() }
        grid.model.selectCell(GridCoord(row: 2, displayColumn: 1))
        let selection = grid.model.selection
        try #require(page(grid) > grid.main.rowHeight)

        try pressPage(grid, down: true)

        #expect(offset(grid) == page(grid))
        #expect(grid.model.selection == selection)
        #expect(grid.main.selectedRowIndexes == IndexSet(integer: 2))
    }

    @Test("Page Up scrolls back a page")
    func pageUpScrollsBack() throws {
        let grid = makeGrid()
        defer { grid.close() }

        try pressPage(grid, down: true)
        try pressPage(grid, down: true)
        try pressPage(grid, down: false)

        #expect(offset(grid) == page(grid))
    }

    @Test("Option-Page Down scrolls the same page")
    func optionPageDownScrolls() throws {
        let grid = makeGrid()
        defer { grid.close() }
        grid.model.selectCell(GridCoord(row: 2, displayColumn: 1))
        let selection = grid.model.selection

        try pressPage(grid, down: true, modifiers: .option)

        #expect(offset(grid) == page(grid))
        #expect(grid.model.selection == selection)
    }

    @Test("Command-Page Down stays a key for the views above the grid")
    func chordedPageKeyPassesUp() throws {
        let grid = makeGrid()
        defer { grid.close() }
        let recorder = KeyRecordingView(frame: grid.controller.view.frame)
        grid.window.contentView = recorder
        recorder.addSubview(grid.controller.view)
        grid.layout()
        grid.focus()

        try pressPage(grid, down: true, modifiers: .command)

        #expect(recorder.keyDowns == 1)
        #expect(offset(grid) == 0)
    }

    @Test("The frozen pane follows a page")
    func frozenPaneFollows() throws {
        let grid = makeGrid()
        defer { grid.close() }
        grid.model.updateColumnLayout { $0.frozenColumnCount = 1 }
        grid.layout()
        try #require(!grid.frozenScrollView.isHidden)

        try pressPage(grid, down: true)

        #expect(offset(grid) == page(grid))
        #expect(grid.frozenScrollView.contentView.bounds.origin.y == grid.mainScrollView.contentView.bounds.origin.y)
    }
}
