//
//  ToolPaneBarThemeTests.swift
//  TableProTests
//
//  A bar or pane fill over the themed detail pane keeps the system fill it drew, and draws nothing
//  while the theme colors the window, so the pane's own color shows through it.
//

import AppKit
import Combine
import SwiftUI
@testable import TablePro
import TableProTheme
import Testing

private struct ToolPaneVersionHistoryProvider: VersionHistoryProvider {
    let notice: VersionHistoryNotice?

    func loadHistory() async throws -> VersionHistoryPage {
        VersionHistoryPage(entries: [VersionHistoryEntry(reference: .current)], notice: notice)
    }

    func content(of reference: VersionHistoryReference) async throws -> String {
        ""
    }

    func prepareRestore(_ reference: VersionHistoryReference) async throws -> VersionRestorePlan {
        throw VersionHistoryError.versionNotFound
    }
}

@MainActor
struct ToolPaneBarThemeTests {
    private static let size = CGSize(width: 480, height: 240)

    private func color(of view: some View, at point: CGPoint) throws -> NSColor {
        try ThemeTestFixture.color(
            of: view.frame(width: Self.size.width, height: Self.size.height),
            at: point,
            colorScheme: .dark
        )
    }

    private func expectDropsFill(_ view: some View, at point: CGPoint, native: some ShapeStyle) throws {
        try ThemeTestFixture.adopting(.builtIn, appearance: .dark) {
            let expected = try ThemeTestFixture.filled(native, colorScheme: .dark)
            let unthemed = try color(of: view, at: point)
            #expect(ThemeTestFixture.matches(unthemed, expected), "the default pair drew \(unthemed), native \(expected)")

            try ThemeTestFixture.adopt([.windowBackdrop: ThemeTestFixture.windowHex], appearance: .dark)
            let themed = try color(of: view, at: point)
            #expect(themed.alphaComponent < 0.05, "the bar drew \(themed) over a themed window")

            try ThemeTestFixture.adopt([
                .editorBackground: ThemeTestFixture.editorHex,
                .gridBackground: ThemeTestFixture.gridHex,
            ], appearance: .dark)
            let unrelated = try color(of: view, at: point)
            #expect(ThemeTestFixture.matches(unrelated, expected), "another slot drew \(unrelated)")
        }
    }

    private func versionHistory(notice: VersionHistoryNotice? = nil) async -> VersionHistoryViewModel {
        let viewModel = VersionHistoryViewModel(
            subject: .savedQuery(id: UUID()),
            provider: ToolPaneVersionHistoryProvider(notice: notice),
            refreshSignal: Empty().eraseToAnyPublisher()
        )
        await viewModel.loadList()
        return viewModel
    }

    @Test("The query plan bar keeps its control background until the theme colors the window")
    func queryPlanBar() throws {
        let view = QueryPlanResultView(
            rawText: "not a plan",
            databaseType: .postgresql,
            executionTime: nil,
            plan: nil,
            tabState: QueryPlanTabState(),
            planState: QueryPlanViewState()
        )
        try expectDropsFill(view, at: CGPoint(x: 0.004, y: 0.008), native: Color(nsColor: .controlBackgroundColor))
    }

    @Test("The unparsed plan notice has no fill of its own, whether or not the theme colors the window")
    func queryPlanNotice() throws {
        let view = QueryPlanResultView(
            rawText: "not a plan",
            databaseType: .postgresql,
            executionTime: nil,
            plan: nil,
            tabState: QueryPlanTabState(),
            planState: QueryPlanViewState()
        )
        try ThemeTestFixture.adopting(.builtIn, appearance: .dark) {
            let notice = try noticePoint(in: view)
            let unthemed = try color(of: view, at: notice)
            #expect(unthemed.alphaComponent < 0.05, "the notice drew \(unthemed)")

            try ThemeTestFixture.adopt([.windowBackdrop: ThemeTestFixture.windowHex], appearance: .dark)
            let themed = try color(of: view, at: notice)
            #expect(themed.alphaComponent < 0.05, "the notice drew \(themed) over a themed window")
        }
    }

    // The notice starts under the bar's fill and a divider, and is taller than the 8 pt this goes down.
    private func noticePoint(in view: QueryPlanResultView) throws -> CGPoint {
        let control = try ThemeTestFixture.filled(Color(nsColor: .controlBackgroundColor), colorScheme: .dark)
        let rep = try ThemeTestFixture.bitmap(
            of: view.frame(width: Self.size.width, height: Self.size.height),
            colorScheme: .dark
        )
        let scale = CGFloat(rep.pixelsHigh) / Self.size.height
        let barEnd = try #require((0 ..< rep.pixelsHigh).first { y in
            ThemeTestFixture.pixel(rep, x: 2, y: y).map { !ThemeTestFixture.matches($0, control) } ?? false
        })
        try #require(barEnd > 0)
        return CGPoint(x: 0.004, y: (CGFloat(barEnd) + 8 * scale) / CGFloat(rep.pixelsHigh))
    }

    @Test("The version history header keeps its control background until the theme colors the window")
    func versionHistoryHeader() async throws {
        let view = VersionHistoryDetailHeader(viewModel: await versionHistory())
        // The header keeps its own height, centred in the frame.
        try expectDropsFill(view, at: CGPoint(x: 0.004, y: 0.5), native: Color(nsColor: .controlBackgroundColor))
    }

    @Test("The version history notice keeps its control background until the theme colors the window")
    func versionHistoryNotice() async throws {
        let viewModel = await versionHistory(notice: .keepsLatestVersions(50))
        #expect(viewModel.page.notice != nil)
        let view = VersionHistoryListPane(viewModel: viewModel)
        try expectDropsFill(view, at: CGPoint(x: 0.004, y: 0.99), native: Color(nsColor: .controlBackgroundColor))
    }

    @Test("A server tool's bar keeps its material until the theme colors the window")
    func serverToolBar() throws {
        let bar = ToolPaneBar(
            scope: "shop",
            refresh: ToolRefresh(isRefreshing: false, lastUpdated: nil, identifier: "tool-refresh", perform: {}),
            controls: { EmptyView() }
        )
        try expectDropsFill(bar, at: CGPoint(x: 0.004, y: 0.5), native: .bar)
    }
}

/// The scope pane sits in an AppKit split view, which only a real hosting view draws.
@MainActor
struct PrivilegeScopePaneThemeTests {
    private static let size = NSSize(width: 720, height: 360)

    private func snapshot(_ view: some View) throws -> NSBitmapImageRep {
        let host = NSHostingView(rootView: view.frame(width: Self.size.width, height: Self.size.height))
        host.frame = NSRect(origin: .zero, size: Self.size)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.size),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .darkAqua)
        window.contentView = host
        defer { window.contentView = nil }
        host.layoutSubtreeIfNeeded()
        let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        return bitmap
    }

    private func corner(of view: some View) throws -> NSColor {
        let rep = try snapshot(view)
        return try #require(ThemeTestFixture.pixel(rep, x: 3, y: 3))
    }

    @Test("The privilege scope pane keeps its control background until the theme colors the window")
    func scopePane() throws {
        let viewModel = UsersRolesViewModel(connectionId: UUID(), databaseType: .postgresql)
        let pane = PrivilegeEditorPane(viewModel: viewModel)
        try ThemeTestFixture.adopting(.builtIn, appearance: .dark) {
            let native = try corner(of: Color(nsColor: .controlBackgroundColor))
            let unthemed = try corner(of: pane)
            #expect(ThemeTestFixture.matches(unthemed, native), "the default pair drew \(unthemed), native \(native)")

            try ThemeTestFixture.adopt([.windowBackdrop: ThemeTestFixture.windowHex], appearance: .dark)
            let themed = try corner(of: pane)
            #expect(themed.alphaComponent < 0.05, "the pane drew \(themed) over a themed window")
        }
    }
}
