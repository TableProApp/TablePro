//
//  DataGridEmptyStateTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct DataGridEmptyStateTests {
    private static let emptyOrders = TableRows.from(
        queryRows: [[PluginCellValue]](),
        columns: ["id", "status"],
        columnTypes: [.integer(rawType: "INT"), .text(rawType: "TEXT")]
    )

    @Test("An empty table says it has no rows and offers Add Row and Import Data")
    func noRowsOffersAddRowAndImport() {
        var added = 0
        var imported = 0
        let state = DataGridEmptyState(kind: .noRows, subject: "orders", offersImport: true)
        let content = StatePaneContent(DataGridEmptyStatePane.paneState(
            for: state,
            actions: DataGridEmptyStatePane.Actions(addRow: { added += 1 }, importData: { imported += 1 })
        ))

        #expect(content.kind == .empty)
        #expect(content.title == "No Rows")
        #expect(content.message == "orders has no rows.")
        #expect(content.primary?.title == "Add Row")
        #expect(content.secondary.map { $0.title } == ["Import Data…"])
        content.primary?.perform()
        content.secondary.first?.perform()
        #expect(added == 1)
        #expect(imported == 1)
    }

    @Test("A table the user cannot write to says it is empty and offers nothing")
    func readOnlyEmptyTableOffersNothing() {
        let state = DataGridEmptyState(kind: .noRows, subject: "orders")
        let content = StatePaneContent(DataGridEmptyStatePane.paneState(for: state, actions: .init()))

        #expect(content.title == "No Rows")
        #expect(content.actions.isEmpty)
    }

    @Test("A filter that matched nothing offers Clear Filter, and Edit Filter only while the bar is hidden")
    func noMatchingRowsOffersClearFilter() {
        var cleared = 0
        let hiddenBar = StatePaneContent(DataGridEmptyStatePane.paneState(
            for: DataGridEmptyState(kind: .noMatchingRows, subject: "orders", offersEditFilter: true),
            actions: DataGridEmptyStatePane.Actions(clearFilter: { cleared += 1 })
        ))
        let openBar = StatePaneContent(DataGridEmptyStatePane.paneState(
            for: DataGridEmptyState(kind: .noMatchingRows, subject: "orders"),
            actions: .init()
        ))

        #expect(hiddenBar.kind == .filteredEmpty)
        #expect(hiddenBar.title == "No Matching Rows")
        #expect(hiddenBar.message == "No rows in orders match the filter.")
        #expect(hiddenBar.primary?.title == "Clear Filter")
        #expect(hiddenBar.secondary.map { $0.title } == ["Edit Filter"])
        #expect(openBar.secondary.isEmpty)
        hiddenBar.primary?.perform()
        #expect(cleared == 1)
    }

    @Test("The state lies over the grid's body below its header, and goes when a row is added")
    func stateShowsUnderTheHeaderUntilARowArrives() throws {
        let grid = HostedDataGrid(rows: Self.emptyOrders)
        defer { grid.close() }
        grid.model.emptyState = DataGridEmptyState(kind: .noRows, subject: "orders")
        grid.layout()

        let view = try #require(grid.container.emptyStateView)
        let header = try #require(grid.main.headerView)
        let headerBottom = grid.container.convert(header.bounds, from: header).maxY
        #expect(view.frame.minY >= headerBottom - 0.5)
        #expect(view.frame.height > 0)
        #expect(grid.container.bounds.contains(view.frame))

        grid.model.apply(grid.owner.tableRows.appendInsertedRow(values: [.text("1"), .text("new")]))
        #expect(grid.container.emptyStateView == nil)
    }

    @Test("A grid with rows never shows the state, and one with no state to show stays bare")
    func stateNeedsNoRowsAndAnOwnerState() {
        let withRows = HostedDataGrid(rows: GridFixtureRows.people)
        defer { withRows.close() }
        withRows.model.emptyState = DataGridEmptyState(kind: .noRows, subject: "people")
        #expect(withRows.container.emptyStateView == nil)

        let bare = HostedDataGrid(rows: Self.emptyOrders)
        defer { bare.close() }
        #expect(bare.container.emptyStateView == nil)
        bare.model.emptyState = DataGridEmptyState(kind: .noRows, subject: "orders")
        #expect(bare.container.emptyStateView != nil)
        bare.model.emptyState = nil
        #expect(bare.container.emptyStateView == nil)
    }

    // Past the last row the table stripes its bands and draws a line per column; under the message the field is plain.
    @Test("Under the state the table draws its background alone, with no stripes or column lines")
    func fieldIsPlainUnderTheState() throws {
        let grid = HostedDataGrid(rows: Self.emptyOrders)
        defer { grid.close() }
        let table = grid.main
        table.usesAlternatingRowBackgroundColors = true
        grid.model.emptyState = DataGridEmptyState(kind: .noRows, subject: "orders")
        let bounds = table.bounds
        let rep = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(bounds.width.rounded(.up)), pixelsHigh: Int(bounds.height.rounded(.up)),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0
        ))
        let context = try #require(NSGraphicsContext(bitmapImageRep: rep))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        table.drawBackground(inClipRect: bounds)
        NSGraphicsContext.restoreGraphicsState()

        let pitch = table.rowHeight + table.intercellSpacing.height
        let samples = (0..<4).compactMap { band in
            rep.colorAt(x: Int(bounds.width / 2), y: Int(pitch * (CGFloat(band) + 0.5)))?.usingColorSpace(.deviceRGB)
        }
        #expect(samples.count == 4)
        #expect(Set(samples.map { "\($0.redComponent) \($0.greenComponent) \($0.blueComponent)" }).count == 1)
    }

    @Test("A double-click on the state adds a row, as it does on the empty grid under it")
    func doubleClickAddsARow() throws {
        var configuration = DataGridConfiguration()
        configuration.isEditable = true
        configuration.commands.insert(.addRow)
        let grid = HostedDataGrid(rows: Self.emptyOrders, configuration: configuration)
        defer { grid.close() }
        grid.model.emptyState = DataGridEmptyState(kind: .noRows, subject: "orders")
        grid.layout()
        let view = try #require(grid.container.emptyStateView)
        let host = try #require(view.subviews.first)
        let location = view.convert(NSPoint(x: 8, y: 8), to: nil)
        func click(_ count: Int) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(
                with: .leftMouseDown, location: location, modifierFlags: [], timestamp: 0,
                windowNumber: grid.window.windowNumber, context: nil, eventNumber: 0, clickCount: count, pressure: 1
            ))
        }

        host.mouseDown(with: try click(1))
        #expect(grid.owner.addRowRequests == 0)
        host.mouseDown(with: try click(2))
        #expect(grid.owner.addRowRequests == 1)
    }

    @Test("A right-click on the state opens the grid's empty-space menu")
    func rightClickReachesTheEmptySpaceMenu() throws {
        let grid = HostedDataGrid(rows: Self.emptyOrders)
        defer { grid.close() }
        grid.model.emptyState = DataGridEmptyState(kind: .noRows, subject: "orders")
        let view = try #require(grid.container.emptyStateView)
        let marker = NSMenu(title: "empty space")
        view.emptySpaceMenu = { marker }
        let event = try #require(NSEvent.mouseEvent(
            with: .rightMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: grid.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
        ))

        #expect(view.menu(for: event) === marker)
    }
}
