//
//  SidebarOutlineGroupRowTests.swift
//  TableProTests
//

import AppKit
import TableProTestSupport
import Testing

@testable import TablePro

// A section header's count sat flush right at rest and moved left whenever the pointer showed the show/hide control.
@MainActor
struct SidebarOutlineGroupRowTests {
    private final class Node: NSObject {
        let title: String
        let children: [Node]

        init(_ title: String, children: [Node] = []) {
            self.title = title
            self.children = children
        }
    }

    private final class Source: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
        let sections = [
            Node("Tables", children: [Node("customers"), Node("orders")]),
            Node("Views", children: [Node("recent_orders")]),
        ]

        func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
            (item as? Node)?.children.count ?? sections.count
        }

        func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
            (item as? Node)?.children[index] ?? sections[index]
        }

        func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
            !((item as? Node)?.children.isEmpty ?? true)
        }

        func outlineView(_ outlineView: NSOutlineView, isGroupItem item: Any) -> Bool {
            sections.contains { $0 === item as? Node }
        }

        func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?, item: Any) -> NSView? {
            guard let node = item as? Node else { return nil }
            let cell = NSTableCellView()
            let title = NSTextField(labelWithString: node.title)
            title.translatesAutoresizingMaskIntoConstraints = false
            cell.addSubview(title)
            cell.textField = title
            var constraints = [
                title.leadingAnchor.constraint(equalTo: cell.leadingAnchor),
                title.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
            ]
            if !node.children.isEmpty {
                let count = NSTextField(labelWithString: "\(node.children.count)")
                count.identifier = NSUserInterfaceItemIdentifier("count")
                count.translatesAutoresizingMaskIntoConstraints = false
                cell.addSubview(count)
                constraints += [
                    count.trailingAnchor.constraint(equalTo: cell.trailingAnchor),
                    count.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                ]
            }
            NSLayoutConstraint.activate(constraints)
            return cell
        }
    }

    private struct Fixture {
        let window: NSWindow
        let outlineView: SidebarOutlineView
        let source: Source
    }

    private static func makeFixture(width: CGFloat = 280, onScreen: Bool = false) -> Fixture {
        let outlineView = SidebarOutlineView()
        let scrollView = SidebarOutlineScaffold.makeScrollView(
            outlineView: outlineView,
            configuration: SidebarOutlineScaffold.Configuration(
                columnIdentifier: "GroupRowColumn",
                allowsMultipleSelection: false,
                rowSizePreference: .medium
            )
        )
        scrollView.frame = NSRect(x: 0, y: 0, width: width, height: 300)
        let source = Source()
        outlineView.dataSource = source
        outlineView.delegate = source
        let window = NSWindow(contentRect: scrollView.frame, styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scrollView
        if onScreen {
            // Off every display, so nothing shows; AppKit installs the hover tracking only in a window that is ordered in.
            window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
            window.orderBack(nil)
        }
        outlineView.sizeLastColumnToFit()
        outlineView.reloadData()
        outlineView.expandItem(nil, expandChildren: true)
        window.layoutIfNeeded()
        outlineView.layoutSubtreeIfNeeded()
        return Fixture(window: window, outlineView: outlineView, source: source)
    }

    private struct Measured: Equatable {
        let cell: NSRect
        let count: NSRect
    }

    private static func measure(_ outlineView: NSOutlineView, row: Int) throws -> Measured {
        outlineView.layoutSubtreeIfNeeded()
        let rowView = try #require(outlineView.rowView(atRow: row, makeIfNecessary: false))
        let cell = try #require(rowView.view(atColumn: 0) as? NSView)
        cell.layoutSubtreeIfNeeded()
        let count = try #require(cell.subviews.first { $0.identifier?.rawValue == "count" })
        return Measured(cell: cell.frame, count: cell.convert(count.alignmentRect(forFrame: count.frame), to: rowView))
    }

    private static func hoverArea(row: Int, in outlineView: NSOutlineView) -> NSTrackingArea? {
        let rowRect = outlineView.rect(ofRow: row)
        let center = NSPoint(x: rowRect.midX, y: rowRect.midY)
        return outlineView.trackingAreas
            .filter { $0.rect.contains(center) }
            .min { $0.rect.width * $0.rect.height < $1.rect.width * $1.rect.height }
    }

    // AppKit installs a group row's hover tracking on a later pass of the run loop.
    private static func awaitHoverArea(row: Int, in outlineView: NSOutlineView) async -> NSTrackingArea? {
        _ = try? await waitUntil(timeout: .seconds(3)) { hoverArea(row: row, in: outlineView) != nil }
        return hoverArea(row: row, in: outlineView)
    }

    private static func send(_ type: NSEvent.EventType, through area: NSTrackingArea, in outlineView: NSOutlineView) -> Bool {
        guard let owner = area.owner as? NSObject else { return false }
        let pointer = Unmanaged.passUnretained(area).toOpaque()
        guard let event = NSEvent.enterExitEvent(
            with: type,
            location: outlineView.convert(NSPoint(x: area.rect.midX, y: area.rect.midY), to: nil),
            modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: outlineView.window?.windowNumber ?? 0,
            context: nil,
            eventNumber: 0,
            trackingNumber: Int(bitPattern: pointer),
            userData: pointer
        ), event.trackingArea === area else { return false }
        let selector = type == .mouseEntered
            ? #selector(NSResponder.mouseEntered(with:))
            : #selector(NSResponder.mouseExited(with:))
        guard owner.responds(to: selector) else { return false }
        owner.perform(selector, with: event)
        return true
    }

    // The hover path goes through AppKit's own tracking areas, which other macOS builds may install differently.
    static func hoverShowsTheControl() async -> Bool {
        let fixture = makeFixture(onScreen: true)
        defer { fixture.window.orderOut(nil) }
        guard let area = await awaitHoverArea(row: 0, in: fixture.outlineView),
              send(.mouseEntered, through: area, in: fixture.outlineView) else { return false }
        return !fixture.outlineView.frameOfOutlineCell(atRow: 0).isEmpty
    }

    @Test("A trailing control ends the cell where the control begins")
    func trailingControlEndsTheCell() {
        let frame = SidebarOutlineView.cellFrame(
            NSRect(x: 14, y: 0, width: 264, height: 19),
            besideShowHideControl: NSRect(x: 255, y: 0, width: 15, height: 19)
        )

        #expect(frame == NSRect(x: 14, y: 0, width: 241, height: 19))
    }

    @Test("A leading control in a right-to-left layout starts the cell after it")
    func leadingControlStartsTheCell() {
        let frame = SidebarOutlineView.cellFrame(
            NSRect(x: 2, y: 0, width: 264, height: 19),
            besideShowHideControl: NSRect(x: 10, y: 0, width: 15, height: 19)
        )

        #expect(frame == NSRect(x: 25, y: 0, width: 241, height: 19))
    }

    @Test("A frame already clear of the control, or with no control, is left alone")
    func clearFrameIsUnchanged() {
        let frame = NSRect(x: 14, y: 0, width: 200, height: 19)

        #expect(SidebarOutlineView.cellFrame(frame, besideShowHideControl: NSRect(x: 255, y: 0, width: 15, height: 19)) == frame)
        #expect(SidebarOutlineView.cellFrame(frame, besideShowHideControl: .zero) == frame)
    }

    @Test("At rest a section header's cell already leaves the show/hide control's room")
    func restingHeaderLeavesTheControlsRoom() throws {
        let fixture = Self.makeFixture()
        let outlineView = fixture.outlineView

        for row in [0, outlineView.row(forItem: fixture.source.sections[1])] {
            let rowView = try #require(outlineView.rowView(atRow: row, makeIfNecessary: false))
            let control = try #require(outlineView.showHideControl(in: rowView))
            let measured = try Self.measure(outlineView, row: row)

            #expect(control.isHidden)
            #expect(measured.cell.maxX == control.frame.minX)
            #expect(measured.count.maxX == control.frame.minX)
            #expect(outlineView.convert(outlineView.frameOfCell(atColumn: -1, row: row), to: rowView) == measured.cell)
        }
    }

    @Test("A wider or narrower list keeps the room beside the control")
    func resizedListKeepsTheRoom() throws {
        let fixture = Self.makeFixture()
        let outlineView = fixture.outlineView

        for width in [360.0, 220.0] {
            fixture.window.setContentSize(NSSize(width: width, height: 300))
            fixture.window.layoutIfNeeded()
            let rowView = try #require(outlineView.rowView(atRow: 0, makeIfNecessary: false))
            let control = try #require(outlineView.showHideControl(in: rowView))

            #expect(try Self.measure(outlineView, row: 0).cell.maxX == control.frame.minX)
        }
    }

    @Test(
        "Hovering a section header shows the control without moving the count",
        .enabled("AppKit shows a group row's show/hide control from its hover tracking area") {
            await Self.hoverShowsTheControl()
        }
    )
    func hoverLeavesTheCountInPlace() async throws {
        let fixture = Self.makeFixture(onScreen: true)
        defer { fixture.window.orderOut(nil) }
        let outlineView = fixture.outlineView
        let area = try #require(await Self.awaitHoverArea(row: 0, in: outlineView))
        let rowView = try #require(outlineView.rowView(atRow: 0, makeIfNecessary: false))
        let control = try #require(outlineView.showHideControl(in: rowView))
        let resting = try Self.measure(outlineView, row: 0)

        try #require(Self.send(.mouseEntered, through: area, in: outlineView))
        let hovered = try Self.measure(outlineView, row: 0)
        #expect(control.isHidden == false)
        #expect(hovered.count.maxX <= outlineView.convert(outlineView.frameOfOutlineCell(atRow: 0), to: rowView).minX)

        try #require(Self.send(.mouseExited, through: area, in: outlineView))
        let left = try Self.measure(outlineView, row: 0)
        #expect(control.isHidden)

        #expect(hovered == resting)
        #expect(left == resting)
    }
}
