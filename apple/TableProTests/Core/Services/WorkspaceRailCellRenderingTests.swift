//
//  WorkspaceRailCellRenderingTests.swift
//  TableProTests
//
//  The rail shipped a full-width saturated slab behind its label once, which no assertion caught
//  because every test read model state and none of them looked at the cell. These render the cell
//  and read pixels back.
//
//  A free-standing cell is not enough either. A source list restyles a cell's `textField` and pads
//  its rows on layout, so a label line shipped clipped while every free-standing assertion passed
//  (#3244). Geometry is read from cells hosted in the strip's own outline.
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProConnectionLibrary
import Testing

@MainActor
struct WorkspaceRailCellRenderingTests {
    private static let layout = WorkspaceRailMetrics.medium

    private static let layouts = [
        WorkspaceRailMetrics.small,
        WorkspaceRailMetrics.medium,
        WorkspaceRailMetrics.large,
    ]

    private func entry(
        name: String = "production",
        container: String = "app",
        color: ConnectionColor = .none,
        status: ConnectionDisplayStatus = .connected
    ) -> WorkspaceRailEntry {
        var connection = TestFixtures.makeConnection(database: container)
        connection.name = name
        connection.color = color
        return WorkspaceRailEntry(
            workspace: WorkspaceID(connectionId: connection.id, container: container),
            connection: connection,
            status: status,
            containerTarget: .database
        )
    }

    // Pinned to the light appearance so the ink and colour counters read the same on any Mac.
    private func cell(
        name: String = "production",
        container: String = "app",
        color: ConnectionColor,
        status: ConnectionDisplayStatus = .connected,
        layout: WorkspaceRailMetrics.Layout = WorkspaceRailMetrics.medium
    ) -> WorkspaceRailCellView {
        let view = WorkspaceRailCellView(frame: NSRect(
            x: 0, y: 0, width: layout.minimumWidth, height: WorkspaceRailCellView.rowHeight(for: layout)
        ))
        view.appearance = NSAppearance(named: .aqua)
        view.configure(entry: entry(name: name, container: container, color: color, status: status), layout: layout)
        view.layoutSubtreeIfNeeded()
        view.displayIfNeeded()
        return view
    }

    // Measured: `cacheDisplay` does capture a layer-backed subview, and `CALayer.render(in:)`
    // returns an empty bitmap for this tree whether or not the root is layer-backed.
    private func render(_ view: NSView) -> NSBitmapImageRep? {
        guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return nil }
        view.cacheDisplay(in: view.bounds, to: rep)
        return rep
    }

    private func pixelCount(_ rep: NSBitmapImageRep, matching predicate: (NSColor) -> Bool) -> Int {
        pixelCount(
            rep,
            in: NSRect(x: 0, y: 0, width: rep.pixelsWide, height: rep.pixelsHigh),
            matching: predicate
        )
    }

    private func pixelCount(
        _ rep: NSBitmapImageRep,
        in rect: NSRect,
        matching predicate: (NSColor) -> Bool
    ) -> Int {
        var count = 0
        let xRange = max(0, Int(rect.minX)) ..< min(rep.pixelsWide, Int(ceil(rect.maxX)))
        let yRange = max(0, Int(rect.minY)) ..< min(rep.pixelsHigh, Int(ceil(rect.maxY)))
        for y in yRange {
            for x in xRange {
                guard let raw = rep.colorAt(x: x, y: y),
                      let color = raw.usingColorSpace(.sRGB),
                      color.alphaComponent > 0.5 else { continue }
                if predicate(color) { count += 1 }
            }
        }
        return count
    }

    private func differingPixelCount(_ lhs: NSBitmapImageRep, _ rhs: NSBitmapImageRep) -> Int {
        guard lhs.pixelsWide == rhs.pixelsWide, lhs.pixelsHigh == rhs.pixelsHigh else { return .max }
        var count = 0
        for y in 0 ..< lhs.pixelsHigh {
            for x in 0 ..< lhs.pixelsWide where lhs.colorAt(x: x, y: y) != rhs.colorAt(x: x, y: y) {
                count += 1
            }
        }
        return count
    }

    private func bitmapRect(_ viewRect: NSRect, in view: NSView, rep: NSBitmapImageRep) -> NSRect {
        let scaleX = CGFloat(rep.pixelsWide) / view.bounds.width
        let scaleY = CGFloat(rep.pixelsHigh) / view.bounds.height
        return NSRect(
            x: viewRect.minX * scaleX,
            y: (view.bounds.maxY - viewRect.maxY) * scaleY,
            width: viewRect.width * scaleX,
            height: viewRect.height * scaleY
        )
    }

    private func symbolFrame(of tile: NSView) -> NSRect {
        let side = ConnectionTileMetrics.glyphSide(for: tile.frame.width)
        return NSRect(x: tile.frame.midX - side / 2, y: tile.frame.midY - side / 2, width: side, height: side)
    }

    private func isRedish(_ color: NSColor) -> Bool {
        color.redComponent > 0.55 && color.greenComponent < 0.45 && color.blueComponent < 0.45
    }

    private func isSelectedText(_ color: NSColor) -> Bool {
        color.redComponent > 0.75 && color.greenComponent > 0.75 && color.blueComponent > 0.75
    }

    private func isInk(_ color: NSColor) -> Bool {
        color.brightnessComponent < 0.6
    }

    // The defect this suite exists for: a band once covered the label's whole width. The identity now tints only
    // the engine symbol, on the neutral tile Welcome and the switcher draw too.
    @Test("The identity colour tints the tile's symbol and nothing else")
    func identityStaysOnTheSymbol() throws {
        let view = cell(color: .red)
        let rep = try #require(render(view))
        let tile = try #require(view.renderedTile)
        let symbolRect = bitmapRect(symbolFrame(of: tile), in: view, rep: rep)
        let onSymbol = pixelCount(rep, in: symbolRect, matching: isRedish)
        let total = pixelCount(rep, matching: isRedish)

        #expect(onSymbol > 0, "the symbol carries no identity")
        #expect(total - onSymbol <= Int(symbolRect.width + symbolRect.height), "identity escaped the symbol")
    }

    // A tinted symbol on the accent selection can vanish, so the selected row's symbol takes the selected-row
    // foreground, as a source list's own symbols do.
    @Test("The symbol takes the selected-row foreground")
    func symbolFollowsSelection() throws {
        let view = cell(color: .red)
        view.backgroundStyle = .emphasized
        view.layoutSubtreeIfNeeded()
        view.displayIfNeeded()
        let rep = try #require(render(view))
        let tile = try #require(view.renderedTile)
        let symbolRect = bitmapRect(symbolFrame(of: tile), in: view, rep: rep)

        #expect(pixelCount(rep, in: symbolRect, matching: isSelectedText) > 0, "the symbol kept its own tint")
        #expect(pixelCount(rep, matching: isRedish) == 0, "identity stayed on the accent selection")
    }

    @Test("The label adapts to the selected-row foreground")
    func labelAdaptsToSelection() throws {
        let view = cell(color: .none)
        view.backgroundStyle = .emphasized
        view.layoutSubtreeIfNeeded()
        view.displayIfNeeded()
        let rep = try #require(render(view))
        let label = try #require(view.renderedLabel)

        #expect(pixelCount(rep, in: bitmapRect(label.frame, in: view, rep: rep), matching: isSelectedText) > 0)
    }

    @Test("A connection with no colour paints no identity")
    func uncolouredPaintsNothing() throws {
        let view = cell(color: .none)
        let rep = try #require(render(view))

        #expect(pixelCount(rep, matching: isRedish) == 0)
    }

    // A tile names only its database, as the spec's tiles-only width does, so two connections with one database
    // name differ by their tile and their stack, and help and VoiceOver name the connection.
    @Test("Connections with one container still name their connection in help and VoiceOver")
    func duplicateContainersNameTheirConnection() throws {
        let production = cell(name: "podo-prod", container: "gwatop", color: .none)
        let staging = cell(name: "podo-stage", container: "gwatop", color: .none)

        #expect(production.renderedLabel?.stringValue == staging.renderedLabel?.stringValue)
        #expect(production.toolTip?.contains("podo-prod") == true)
        #expect(staging.toolTip?.contains("podo-stage") == true)
        #expect(production.accessibilityLabel()?.contains("podo-prod") == true)
        #expect(staging.accessibilityLabel()?.contains("podo-stage") == true)
    }

    @Test("The tile and the status mark never touch the label, at every rail size")
    func tileAndMarkClearTheLabel() throws {
        for layout in Self.layouts {
            let rail = HostedRail(
                entries: [entry(name: "podo-stage", container: "gwatop", color: .red, status: .failed(cause: "refused"))],
                layout: layout
            )
            let cell = try rail.cell(atRow: 0)
            let label = try #require(cell.renderedLabel)
            let tile = try #require(cell.renderedTile)
            let mark = try #require(cell.renderedStatusMark)

            #expect(cell.bounds.contains(label.frame), "label escaped the \(layout) row")
            #expect(cell.bounds.contains(tile.frame), "tile escaped the \(layout) row")
            #expect(cell.bounds.contains(mark.frame), "status mark escaped the \(layout) row")
            #expect(!tile.frame.intersects(label.frame), "tile overlapped the label in \(layout)")
            #expect(!mark.frame.intersects(label.frame), "status mark overlapped the label in \(layout)")
            #expect(abs(mark.frame.midX - tile.frame.maxX) <= rail.pixel, "mark left the tile's corner in \(layout)")
            #expect(mark.frame.intersects(tile.frame), "mark left the tile in \(layout)")
        }
    }

    // Measured on the shipped rail: an inline mark before the name truncated "analytics" to
    // "an…ics" at the medium width.
    @Test("A status mark leaves a name like analytics untruncated at the medium width")
    func statusMarkLeavesTheNameItsWidth() throws {
        let layout = WorkspaceRailMetrics.medium
        for status in [ConnectionDisplayStatus.failed(cause: "refused"), .lost(cause: nil), .reconnecting(attempt: 1, of: 10)] {
            let marked = try HostedRail(entries: [entry(name: "analytics", container: "app", status: status)], layout: layout)
                .cell(atRow: 0)
            let plain = try HostedRail(entries: [entry(name: "analytics", container: "app")], layout: layout).cell(atRow: 0)
            let label = try #require(marked.renderedLabel)
            let needed = try #require(label.cell).cellSize.width

            #expect(try #require(marked.renderedStatusMark).showsMark, "\(status)")
            #expect(needed <= label.frame.width, "analytics is cut short beside \(status)")
            #expect(label.frame.width == plain.renderedLabel?.frame.width, "the mark took width from the label: \(status)")
        }
    }

    // The defect behind "1…": a source list rewrote the label to its own 13pt run, which needs more
    // height than the row had, so the line was compressed away.
    @Test("The strip's outline leaves a tile's label in its own text style")
    func hostedLabelKeepsItsStyle() throws {
        for layout in Self.layouts {
            for selectedRow in [nil, 0] as [Int?] {
                let rail = HostedRail(
                    entries: [entry(name: "podo-stage", container: "gwatop")],
                    layout: layout,
                    selectedRow: selectedRow
                )
                let value = try #require(try rail.cell(atRow: 0).renderedLabel).attributedStringValue
                let font = value.attribute(.font, at: 0, effectiveRange: nil) as? NSFont

                #expect(value.string == "gwatop")
                #expect(font?.pointSize == layout.tileFont.pointSize, "label restyled in \(layout)")
            }
        }
    }

    @Test("A tile's label is laid out at its full height in the strip's outline")
    func hostedLabelIsNeverSqueezed() throws {
        for layout in Self.layouts {
            for selectedRow in [nil, 0] as [Int?] {
                let rail = HostedRail(
                    entries: [entry(name: "a-very-long-production-connection", container: "a_very_long_database")],
                    layout: layout,
                    selectedRow: selectedRow
                )
                let cell = try rail.cell(atRow: 0)
                let label = try #require(cell.renderedLabel)

                #expect(
                    label.frame.height >= label.intrinsicContentSize.height - 0.5,
                    "label squeezed to \(label.frame.height) of \(label.intrinsicContentSize.height) in \(layout)"
                )
                #expect(cell.bounds.contains(label.frame), "label escaped the \(layout) row")
            }
        }
    }

    // What #3522 asked for: a name the narrowest strip cuts short reads in full once the strip is
    // dragged wide, at its full height.
    @Test("A strip dragged wide shows a long name in full")
    func wideStripShowsTheWholeName() throws {
        let tile = entry(name: "vladimir-production.ru", container: "vladimir_group_ledger")
        for layout in Self.layouts {
            let narrow = try #require(HostedRail(entries: [tile], layout: layout).cell(atRow: 0).renderedLabel)
            let wide = try #require(
                HostedRail(entries: [tile], layout: layout, width: WorkspaceRailMetrics.maximumWidth)
                    .cell(atRow: 0).renderedLabel
            )
            let needed = try #require(wide.cell).cellSize.width

            #expect(needed > narrow.frame.width, "the name already fits the \(layout) minimum")
            #expect(needed <= wide.frame.width, "the name is cut short at the maximum width in \(layout)")
            #expect(wide.frame.height >= wide.intrinsicContentSize.height - 0.5, "label squeezed in \(layout)")
        }
    }

    // The selection fill covers the whole row, so the cell's own edges are the fill's, and the
    // padding inside them is all that separates one tile from the next. Centring an odd number of
    // points snaps to whole pixels on a 1x display, so the two sides may differ by one pixel there.
    @Test("A tile has as much space above its glyph as below its label")
    func hostedTileIsBalanced() throws {
        let cases: [(String, ConnectionDisplayStatus)] = [
            ("gwatop", .connected), ("", .connected), ("gwatop", .failed(cause: "refused")), ("gwatop", .notConnected),
        ]
        for layout in Self.layouts {
            for (container, status) in cases {
                let rail = HostedRail(
                    entries: [entry(name: "podo-stage", container: container, status: status)],
                    layout: layout
                )
                let cell = try rail.cell(atRow: 0)
                let rowView = try #require(rail.table.rowView(atRow: 0, makeIfNecessary: false))
                let margins = try verticalMargins(of: cell)

                #expect(abs(cell.frame.height - rowView.frame.height) < 0.5, "the fill is taller than the tile")
                #expect(
                    abs(margins.top - margins.bottom) <= rail.pixel + 0.001,
                    "\(margins.top)pt above the glyph, \(margins.bottom)pt below the label in \(layout)"
                )
                #expect(abs(margins.top - layout.padding) <= rail.pixel + 0.001, "tile padding in \(layout)")
            }
        }
    }

    @Test("The tile and its label sit the same distance apart with or without a colour")
    func hostedGapIgnoresTheColour() throws {
        for layout in Self.layouts {
            for color in [ConnectionColor.none, .red] {
                let rail = HostedRail(entries: [entry(container: "app", color: color)], layout: layout)
                let cell = try rail.cell(atRow: 0)
                let glyph = try glyphRect(in: cell)
                let label = try #require(cell.renderedLabel)
                let gap = cell.isFlipped ? label.frame.minY - glyph.maxY : glyph.minY - label.frame.maxY

                #expect(abs(gap - WorkspaceRailMetrics.iconLabelGap) <= 0.5, "gap \(gap) in \(layout), \(color)")
            }
        }
    }

    // The label left the `textField` outlet, which is where the default drag image finds it. Like
    // AppKit's own, it is drawn in the normal style from the selected row too, or it would be white
    // on a clear image over a light window.
    @Test("Dragging an entry carries its label, legible whether or not the entry is selected")
    func dragImageCarriesTheLabel() throws {
        for style in [NSView.BackgroundStyle.normal, .emphasized] {
            let view = cell(color: .none)
            view.backgroundStyle = style
            let label = try #require(view.renderedLabel)
            let component = try #require(view.draggingImageComponents.first { $0.key == .label })
            let image = try #require(component.contents as? NSImage)
            let data = try #require(image.tiffRepresentation)
            let rep = try #require(NSBitmapImageRep(data: data))

            #expect(component.frame == view.convert(label.bounds, from: label))
            #expect(view.draggingImageComponents.contains { $0.key == .icon })
            #expect(pixelCount(rep, matching: isInk) > 0, "drag label has no dark ink in the \(style) style")
            #expect(label.cell?.backgroundStyle == style, "drawing the drag image left the row restyled")
        }
    }

    private func glyphRect(in cell: WorkspaceRailCellView) throws -> NSRect {
        let tile = try #require(cell.renderedTile)
        return tile.alignmentRect(forFrame: tile.frame)
    }

    private func verticalMargins(of cell: WorkspaceRailCellView) throws -> (top: CGFloat, bottom: CGFloat) {
        let glyph = try glyphRect(in: cell)
        let label = try #require(cell.renderedLabel)
        guard cell.isFlipped else {
            return (cell.bounds.maxY - glyph.maxY, label.frame.minY - cell.bounds.minY)
        }
        return (glyph.minY - cell.bounds.minY, cell.bounds.maxY - label.frame.maxY)
    }

    @Test("The scroll geometry puts every row where the strip's table puts it")
    func scrollGeometryMatchesTheTable() throws {
        for layout in Self.layouts {
            let entries = (0 ..< 12).map { entry(name: "connection \($0)", container: "db\($0)") }
            let rail = HostedRail(entries: entries, layout: layout)
            let geometry = rail.table.scrollGeometry(viewportHeight: 300)

            #expect(geometry.rowCount == 12)
            for row in 0 ..< 12 {
                let rect = rail.table.rect(ofRow: row)
                #expect(abs(geometry.top(ofRow: row) - rect.minY) < 0.001, "row \(row) top in \(layout)")
                #expect(abs(geometry.top(ofRow: row + 1) - rect.maxY) < 0.001)
            }
        }
    }

    // A connection's stack reads as one group only while its tiles sit closer to each other than to
    // the next connection's.
    @Test("Tiles of one connection sit closer together than tiles of different connections")
    func stackedTilesSitCloser() throws {
        for layout in Self.layouts {
            let first = entry(name: "billing", container: "billing")
            let second = WorkspaceRailEntry(
                workspace: WorkspaceID(connectionId: first.workspace.connectionId, container: "reporting"),
                connection: first.connection,
                status: .connected,
                containerTarget: .database
            )
            let other = entry(name: "orders", container: "orders")
            let rail = HostedRail(entries: [first, second, other], layout: layout)
            let glyphs = try (0 ..< 3).map { row -> NSRect in
                let cell = try rail.cell(atRow: row)
                return cell.convert(try glyphRect(in: cell), to: rail.table)
            }
            let flipped = rail.table.isFlipped
            func gap(_ upper: NSRect, _ lower: NSRect) -> CGFloat {
                flipped ? lower.minY - upper.maxY : upper.minY - lower.maxY
            }

            #expect(gap(glyphs[0], glyphs[1]) < gap(glyphs[1], glyphs[2]), "the stack does not read as one in \(layout)")
        }
    }
}

// The strip's own outline in a window, holding real tiles, each entry its own connection's stack
// unless two share a connection. Never closed, only released: closing a window inside the test
// host can take the host down.
@MainActor
private final class HostedRail: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
    let table = WorkspaceRailOutlineView()
    private let window: NSWindow
    private let items: [WorkspaceRailItem]
    private let layout: WorkspaceRailMetrics.Layout

    init(
        entries: [WorkspaceRailEntry],
        layout: WorkspaceRailMetrics.Layout,
        selectedRow: Int? = nil,
        width: CGFloat? = nil
    ) {
        let byWorkspace = Dictionary(entries.map { ($0.workspace, $0) }, uniquingKeysWith: { first, _ in first })
        items = WorkspaceRailGrouping.nodes(entries.map(\.workspace), presentation: .tiles).compactMap { node in
            guard case .entry(let workspace) = node.row, let entry = byWorkspace[workspace] else { return nil }
            let item = WorkspaceRailItem(row: node.row, entries: [entry])
            item.opensGroup = node.opensGroup
            item.closesGroup = node.closesGroup
            return item
        }
        self.layout = layout
        let frame = NSRect(x: 0, y: 0, width: width ?? layout.minimumWidth, height: 600)
        window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        super.init()

        let scrollView = NSScrollView(frame: frame)
        scrollView.documentView = table
        window.contentView = scrollView
        table.dataSource = self
        table.delegate = self
        table.reloadData()
        table.sizeLastColumnToFit()
        if let selectedRow {
            table.selectRowIndexes(IndexSet(integer: selectedRow), byExtendingSelection: false)
        }
        scrollView.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
    }

    // One device pixel in points, the finest step Auto Layout places a frame on.
    var pixel: CGFloat {
        1 / max(1, window.backingScaleFactor)
    }

    func cell(atRow row: Int) throws -> WorkspaceRailCellView {
        try #require(table.view(atColumn: 0, row: row, makeIfNecessary: false) as? WorkspaceRailCellView)
    }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        item == nil ? items.count : 0
    }

    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        items[index]
    }

    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        false
    }

    func outlineView(_ outlineView: NSOutlineView, heightOfRowByItem item: Any) -> CGFloat {
        guard let item = item as? WorkspaceRailItem else { return 0 }
        return WorkspaceRailCellView.rowHeight(for: layout, opensGroup: item.opensGroup, closesGroup: item.closesGroup)
    }

    func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?, item: Any) -> NSView? {
        guard let item = item as? WorkspaceRailItem, let entry = item.lead else { return nil }
        let cell = WorkspaceRailCellView(frame: .zero)
        cell.configure(entry: entry, layout: layout, opensGroup: item.opensGroup)
        return cell
    }
}
