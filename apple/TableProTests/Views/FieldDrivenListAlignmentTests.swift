//
//  FieldDrivenListAlignmentTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import Testing

@MainActor
struct FieldDrivenListAlignmentTests {
    private final class Measured {
        var leading: CGFloat?
    }

    private struct NarrowRow: View {
        let measured: Measured

        var body: some View {
            Text(verbatim: "SELECT 1")
                .fixedSize()
                .background(GeometryReader { proxy in
                    record(proxy.frame(in: .global).minX)
                })
        }

        private func record(_ leading: CGFloat) -> Color {
            measured.leading = leading
            return .clear
        }
    }

    private struct Item: Identifiable {
        let id: String
    }

    private static let frame = NSRect(x: 0, y: 0, width: 300, height: 200)

    private func tableView(in view: NSView) -> NSTableView? {
        if let tableView = view as? NSTableView { return tableView }
        return view.subviews.lazy.compactMap { self.tableView(in: $0) }.first
    }

    @Test("A row narrower than the list starts at its leading edge")
    func narrowRowIsLeading() throws {
        let measured = Measured()
        let cell = FieldDrivenCellView<NarrowRow>(frame: NSRect(x: 0, y: 0, width: 300, height: 40))
        cell.update(rootView: NarrowRow(measured: measured))
        cell.layoutSubtreeIfNeeded()

        let leading = try #require(measured.leading)
        #expect(abs(leading) < 1)
    }

    @Test("A source list's section title lines up with its rows")
    func sourceListHeaderLinesUpWithRows() throws {
        let list = FieldDrivenList(
            sections: [FieldDrivenListSection(id: "day", title: "Friday", items: [Item(id: "one")])],
            selection: .constant([]),
            accessibilityLabel: "Days",
            usesSourceListStyle: true,
            row: { Text(verbatim: $0.id) }
        )
        let host = NSHostingView(rootView: list.frame(width: 300, height: 200))
        host.frame = Self.frame
        let window = NSWindow(contentRect: Self.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()

        let table = try #require(tableView(in: host))
        let header = try #require(table.view(atColumn: 0, row: 0, makeIfNecessary: true))
        table.layoutSubtreeIfNeeded()
        header.layoutSubtreeIfNeeded()
        let label = try #require(header.subviews.first as? NSTextField)
        let text = label.convert(label.alignmentRect(forFrame: label.bounds), to: table)

        #expect(abs(text.minX - table.frameOfCell(atColumn: 0, row: 1).minX) < 1)
    }
}
