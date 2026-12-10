//
//  QuickSwitcherSelectionRenderingTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProTestSupport
import Testing

// Open Quickly's results are a system list: the table AppKit backs it with holds the selection the field moves.
// Reading that table is private rendering, so the cases run only where the probe finds one.
@MainActor
struct QuickSwitcherSelectionRenderingTests {
    private let suite: EphemeralDefaults

    init() throws {
        suite = try EphemeralDefaults()
    }

    static func hostBacksTheListWithATable() async -> Bool {
        guard let suite = try? EphemeralDefaults() else { return false }
        let viewModel = await makeViewModel(tables: ["alpha", "beta", "gamma"], defaults: suite.defaults)
        let panel = HostedPanel(viewModel: viewModel)
        return (try? await waitUntil(timeout: .seconds(5)) { panel.table != nil }) != nil
    }

    private static func makeViewModel(tables: [String], defaults: UserDefaults) async -> QuickSwitcherViewModel {
        let viewModel = QuickSwitcherViewModel(connectionId: UUID(), services: .live, defaults: defaults)
        viewModel.allItems = tables.map { name in
            QuickSwitcherItem(frecencyKey: "table:\(name)", name: name, kind: .table, subtitle: "")
        }
        viewModel.scope = .tables
        await viewModel.flushPendingFilter()
        return viewModel
    }

    @Test(
        "The list selects the row the field's arrows move to (#3785)",
        .enabled("The host backs the list with no table") { await Self.hostBacksTheListWithATable() }
    )
    func selectionFollowsTheModel() async throws {
        let viewModel = await Self.makeViewModel(
            tables: ["Album", "Artist", "Customer", "Employee", "Genre", "Invoice", "InvoiceLine", "MediaType", "Track"],
            defaults: suite.defaults
        )
        let panel = HostedPanel(viewModel: viewModel)
        viewModel.searchText = "e"
        await viewModel.flushPendingFilter()
        try #require(viewModel.flatItems.count > 3)

        try #require(viewModel.groups.allSatisfy { $0.header == nil })

        for step in 0 ..< 3 {
            if step > 0 { viewModel.moveSelection(by: 1) }
            let index = try #require(viewModel.flatItems.firstIndex { $0.id == viewModel.selectedItemId })
            try await waitUntil(timeout: .seconds(3)) { panel.selectedRow == index }
        }
    }

    @Test(
        "A selection moved far down the list is scrolled into view",
        .enabled("The host backs the list with no table") { await Self.hostBacksTheListWithATable() }
    )
    func farSelectionIsRevealed() async throws {
        let viewModel = await Self.makeViewModel(
            tables: (0 ..< 40).map { String(format: "book_%02d", $0) },
            defaults: suite.defaults
        )
        let panel = HostedPanel(viewModel: viewModel)
        viewModel.moveSelection(by: 35)

        try await waitUntil(timeout: .seconds(3)) { panel.selectedRowIsVisible() }
    }
}

@MainActor
private final class HostedPanel {
    private let window: NSWindow

    init(viewModel: QuickSwitcherViewModel) {
        window = ThemeTestFixture.host(
            QuickSwitcherPanelContent(viewModel: viewModel) { _, _ in },
            size: NSSize(width: QuickSwitcherMetrics.width, height: 640)
        )
    }

    var table: NSTableView? {
        window.contentView.flatMap(Self.table(in:))
    }

    var selectedRow: Int? {
        guard let table, table.selectedRowIndexes.count == 1 else { return nil }
        return table.selectedRow
    }

    func selectedRowIsVisible() -> Bool {
        guard let table, table.selectedRow >= 0 else { return false }
        return table.visibleRect.intersects(table.rect(ofRow: table.selectedRow))
    }

    private static func table(in view: NSView) -> NSTableView? {
        if let table = view as? NSTableView { return table }
        return view.subviews.lazy.compactMap { table(in: $0) }.first
    }
}
