import AppKit
import Foundation
import SwiftUI
import TableProNumberFormatting
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

// The pane's floor is `defaultDetailMinThickness`, 400pt; the widths below 380 are margin, not states the window reaches.
// File scope: `@Test(arguments:)` reads its arguments from a nonisolated context, which cannot touch a `@MainActor` static.
private let statusBarHostWidths: [CGFloat] = [1_400, 1_200, 900, 720, 600, 500, 440, 400, 380, 320, 300]

@MainActor
struct ResultStatusBarLayoutTests {
    private func makeBar(
        rowCount: Int,
        hasColumns: Bool,
        tabType: TabType?,
        viewMode: ResultsViewMode,
        pagination: PaginationState = PaginationState(),
        statusMessage: String? = nil,
        selectionSummary: SelectionSummaryState? = nil,
        lastTiming: PluginQueryTiming? = nil
    ) -> ResultStatusBar {
        let snapshot = StatusBarSnapshot(
            tabId: UUID(),
            tabType: tabType,
            hasRows: rowCount > 0,
            hasColumns: hasColumns,
            rowCount: rowCount,
            hasTableName: tabType == .table,
            pagination: pagination,
            statusMessage: statusMessage
        )
        return ResultStatusBar(
            model: ResultStatusModel(snapshot: snapshot, viewMode: viewMode, selectedRowCount: 0),
            snapshot: snapshot,
            paginationCallbacks: Self.paginationCallbacks,
            readoutCallbacks: Self.readoutCallbacks,
            execution: ExecutionReadout(
                tabId: UUID(),
                execution: TabExecutionRegistry(),
                lastTiming: lastTiming,
                onCancel: {}
            ),
            selectionSummary: selectionSummary ?? SelectionSummaryState(),
            isRefreshingSchema: false,
            resultSetMenu: ResultSetMenuModel(entries: [], activeOrdinal: 0, total: 0),
            resultSetActions: .none,
            onExport: nil
        )
    }

    private static let paginationCallbacks = PaginationCallbacks(
        onPrevious: {},
        onNext: {},
        onPageSizeChange: { _ in },
        onShowAll: {},
        onGoToPage: { _ in }
    )

    private static let readoutCallbacks = ResultReadoutCallbacks(onCountExactly: {}, onFetchAll: {})

    private func measuredHeight(of bar: ResultStatusBar) -> CGFloat {
        let host = NSHostingView(rootView: bar)
        host.frame = NSRect(x: 0, y: 0, width: 900, height: 200)
        host.layoutSubtreeIfNeeded()
        return host.fittingSize.height
    }

    // A fresh query tab rendered an 8pt sliver that snapped to 28pt on the first execution.
    @Test("The bar is the same height before and after a result arrives")
    func heightIsConstantAcrossResultStates() {
        let empty = measuredHeight(of: makeBar(
            rowCount: 0, hasColumns: false, tabType: .query, viewMode: .data
        ))
        let populated = measuredHeight(of: makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        ))
        #expect(empty == populated)
        #expect(empty >= StatusBarChrome.height)
    }

    // Clicking between tables collapsed the bar and refilled it in waves.
    @Test("The bar keeps its footprint at every instant of a table reload")
    func heightIsConstantAcrossAReload() {
        var loading = PaginationState(pageSize: 1_000)
        loading.isLoading = true

        var counting = PaginationState(pageSize: 1_000)
        counting.isCountPending = true

        var estimated = PaginationState(totalRowCount: 4_000_000, pageSize: 1_000)
        estimated.isApproximateRowCount = true

        let heights = [
            makeBar(rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: .data,
                    pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)),
            makeBar(rowCount: 0, hasColumns: false, tabType: .table, viewMode: .data, pagination: loading),
            makeBar(rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: .data, pagination: counting),
            makeBar(rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: .data, pagination: estimated),
            makeBar(rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: .data,
                    pagination: PaginationState(totalRowCount: 3_812_004, pageSize: 1_000)),
        ].map(measuredHeight)

        #expect(Set(heights).count == 1, "the bar changed height while a table reloaded")
        #expect(heights.allSatisfy { $0 >= StatusBarChrome.height })
    }

    @Test("The bar is the same height in every result mode")
    func heightIsConstantAcrossModes() {
        let pagination = PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        let heights = [ResultsViewMode.data, .structure, .json, .chart].map { mode in
            measuredHeight(of: makeBar(
                rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: mode, pagination: pagination
            ))
        }
        #expect(Set(heights).count == 1, "controls must not change the bar's height when the mode changes")
    }

    @Test("Chart mode keeps the controls that decide which rows it is drawing")
    func resultScopeVisibilityByMode() {
        #expect(ResultsViewMode.data.showsResultScope)
        #expect(ResultsViewMode.json.showsResultScope)
        #expect(ResultsViewMode.chart.showsResultScope)
        #expect(!ResultsViewMode.structure.showsResultScope)
    }

    @Test("Grid-only controls stay with the grid")
    func gridControlVisibilityByMode() {
        #expect(ResultsViewMode.data.showsColumnControls)
        #expect(ResultsViewMode.json.showsColumnControls)
        #expect(!ResultsViewMode.chart.showsColumnControls)
        #expect(!ResultsViewMode.structure.showsColumnControls)

        #expect(ResultsViewMode.data.showsRowFilters)
        #expect(ResultsViewMode.json.showsRowFilters)
        #expect(!ResultsViewMode.chart.showsRowFilters)
        #expect(!ResultsViewMode.structure.showsRowFilters)
    }

    @Test("A first run's spinner stays on screen when its result lands and drops the bar a tier")
    func revealedSpinnerOutlivesATierChangeAtTheLanding() async throws {
        let tab = QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query)
        var registry = TabExecutionRegistry()
        // A point under the result's widest tier, so the landing itself has to drop the bar a tier.
        let width = NSHostingView(rootView: queryBar(tab: tab, rows: Self.resultRows, registry: registry)).fittingSize.width - 1
        let host = NSHostingView(rootView: queryBar(tab: tab, rows: TableRows(), registry: registry))
        let window = hostingWindow(for: host, width: width)
        defer { window.contentView = nil }

        #expect(spinners(in: host).isEmpty, "An idle tab showed a spinner")

        let claim = registry.claim(tab.id)
        host.rootView = queryBar(tab: tab, rows: TableRows(), registry: registry)
        #expect(await settle(host) { !spinners(in: host).isEmpty }, "The first run never revealed a spinner")

        let landed = queryBar(tab: tab, rows: Self.resultRows, registry: registry)
        host.rootView = landed
        host.layoutSubtreeIfNeeded()

        #expect(
            host.frame.width < NSHostingView(rootView: landed).fittingSize.width,
            "The result fits the bar at its widest tier, so no tier change was tested"
        )
        #expect(
            !spinners(in: host).isEmpty,
            "The tier the result brought in started unrevealed and hid a run that is still going"
        )

        let settled = registry.settle(claim)
        #expect(settled)
        let timing = PluginQueryTiming(total: 0.6)
        host.rootView = queryBar(tab: tab, rows: Self.resultRows, registry: registry, timing: timing)
        #expect(await settle(host) { spinners(in: host).isEmpty }, "The spinner outlived its dwell")
    }

    @Test("A spinner revealed on one query tab is not shown on the tab switched to")
    func revealedSpinnerStaysWithItsTab() async throws {
        let running = QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query)
        let idle = QueryTab(title: "Query 2", query: "SELECT 2", tabType: .query)
        var registry = TabExecutionRegistry()
        _ = registry.claim(running.id)
        let host = NSHostingView(rootView: queryBar(tab: running, rows: TableRows(), registry: registry))
        let window = hostingWindow(for: host, width: 900)
        defer { window.contentView = nil }

        #expect(await settle(host) { !spinners(in: host).isEmpty }, "The running tab never revealed a spinner")

        host.rootView = queryBar(tab: idle, rows: TableRows(), registry: registry)
        host.layoutSubtreeIfNeeded()

        #expect(spinners(in: host).isEmpty, "The tab switched to showed the other tab's Executing and Stop")
    }

    @Test("A tab already running past the grace shows its spinner as soon as it is switched to")
    func longRunningTabRevealsWithoutASecondGrace() async throws {
        let idle = QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query)
        let running = QueryTab(title: "Query 2", query: "SELECT 2", tabType: .query)
        var registry = TabExecutionRegistry()
        _ = registry.claim(running.id, startedAt: .now.advanced(by: .seconds(-2)))
        let host = NSHostingView(rootView: queryBar(tab: idle, rows: TableRows(), registry: registry))
        let window = hostingWindow(for: host, width: 900)
        defer { window.contentView = nil }

        let switchedAt = ContinuousClock.now
        host.rootView = queryBar(tab: running, rows: TableRows(), registry: registry)
        #expect(await settle(host) { !spinners(in: host).isEmpty }, "The running tab never revealed a spinner")
        #expect(
            switchedAt.duration(to: .now) < LoadingRevealPolicy.grace,
            "The grace restarted at the switch instead of counting from when the run began"
        )
    }

    private static let resultRows = TableRows.from(
        queryRows: [[.text("1"), .text("a")]],
        columns: ["id", "name"],
        columnTypes: [.text(rawType: "INTEGER"), .text(rawType: "TEXT")]
    )

    private func queryBar(
        tab: QueryTab,
        rows: TableRows,
        registry: TabExecutionRegistry,
        timing: PluginQueryTiming? = nil
    ) -> ResultStatusBar {
        let snapshot = StatusBarSnapshot(tab: tab, tableRows: rows, isFetching: registry.isBusy(tab.id))
        return ResultStatusBar(
            model: ResultStatusModel(snapshot: snapshot, viewMode: .data, selectedRowCount: 0),
            snapshot: snapshot,
            paginationCallbacks: Self.paginationCallbacks,
            readoutCallbacks: Self.readoutCallbacks,
            execution: ExecutionReadout(tabId: tab.id, execution: registry, lastTiming: timing, onCancel: {}),
            selectionSummary: SelectionSummaryState(),
            isRefreshingSchema: false,
            resultSetMenu: ResultSetMenuModel(entries: [], activeOrdinal: 0, total: 0),
            resultSetActions: .none,
            onExport: nil
        )
    }

    private func hostingWindow(for host: NSView, width: CGFloat) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: StatusBarChrome.height),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        return window
    }

    private func settle(_ host: NSView, until condition: () -> Bool) async -> Bool {
        let met: Void? = try? await waitUntil {
            host.layoutSubtreeIfNeeded()
            return condition()
        }
        return met != nil
    }

    private func spinners(in view: NSView) -> [NSProgressIndicator] {
        views(NSProgressIndicator.self, in: view)
    }

    private func views<Kind: NSView>(_ kind: Kind.Type, in view: NSView) -> [Kind] {
        let own = (view as? Kind).map { [$0] } ?? []
        return own + view.subviews.flatMap { views(kind, in: $0) }
    }

    // MARK: - Width

    private static let wordyDriverMessage = """
    ERROR: relation "public.some_extremely_long_table_name_nobody_would_choose" does not exist \
    at character 15
    """

    // A bar wider than its pane centred the tab column past both edges, hiding the row numbers and the paging.
    @Test("The bar is never wider than its host", arguments: statusBarHostWidths)
    func barNeverExceedsItsHost(width: CGFloat) {
        let bar = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        )
        expectFills(bar, at: width)
    }

    @Test("The structure editor's bar is never wider than its host", arguments: statusBarHostWidths)
    func structureBarNeverExceedsItsHost(width: CGFloat) {
        let bar = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .structure
        )
        expectFills(bar, at: width)
    }

    @Test("A query tab's bar is never wider than its host", arguments: statusBarHostWidths)
    func queryBarNeverExceedsItsHost(width: CGFloat) {
        let bar = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .query,
            viewMode: .data,
            pagination: PaginationState(pageSize: 1_000)
        )
        expectFills(bar, at: width)
    }

    // `ViewThatFits` chooses on ideal size, so a width read off the sentence would drop the bar a tier by itself.
    @Test("A wordy driver message does not widen the bar", arguments: statusBarHostWidths)
    func wordyStatusMessageDoesNotWidenTheBar(width: CGFloat) {
        let bar = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000),
            statusMessage: Self.wordyDriverMessage
        )
        expectFills(bar, at: width)
    }

    private static var estimatedPagination: PaginationState {
        var pagination = PaginationState(totalRowCount: 22, pageSize: 1_000)
        pagination.isApproximateRowCount = true
        return pagination
    }

    @Test("A table with an estimate is never wider than its host", arguments: statusBarHostWidths)
    func estimatedBarNeverExceedsItsHost(width: CGFloat) {
        let bar = makeBar(
            rowCount: 22, hasColumns: true, tabType: .table, viewMode: .data, pagination: Self.estimatedPagination
        )
        #expect(bar.model.controls.showsExactCountAction)
        expectFills(bar, at: width)
    }

    // Count Exactly moved into the readout's popover, so offering it no longer changes the tier.
    @Test("Offering Count Rows Exactly adds nothing to the width the bar asks for")
    func readoutOfferLeavesTheIdealWidthAlone() {
        let offering = makeBar(
            rowCount: 22, hasColumns: true, tabType: .table, viewMode: .data, pagination: Self.estimatedPagination
        )
        var counting = Self.estimatedPagination
        counting.isCountingExact = true
        let settling = makeBar(rowCount: 22, hasColumns: true, tabType: .table, viewMode: .data, pagination: counting)
        #expect(!offering.model.readoutOffers.isEmpty)
        #expect(settling.model.readoutOffers.isEmpty)
        #expect(idealWidth(of: offering) == idealWidth(of: settling))
    }

    @Test("A driver message adds nothing to the width the bar asks for")
    func statusMessageLeavesTheIdealWidthAlone() {
        let plain = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        )
        let wordy = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000),
            statusMessage: Self.wordyDriverMessage
        )
        #expect(idealWidth(of: wordy) == idealWidth(of: plain))
    }

    // MARK: - Selection summary

    // Wide figures with a fraction, so the full line is the longest the readout can draw.
    private static func publishedSummary(coversWholeColumn: Bool = false) -> SelectionSummaryState {
        var accumulator = NumericSummaryAccumulator()
        for value in ["98765432109.875", "12345678901.5", "-4.25"] {
            let accepted = accumulator.add(value)
            #expect(accepted, "\(value) was not read as a number")
        }
        let state = SelectionSummaryState()
        let owner = UUID()
        state.activate(owner)
        state.publish(
            SelectionSummary(
                valueCount: 4,
                emptyCount: 1,
                notANumberCount: 1,
                numbers: accumulator.summary(),
                coversWholeColumn: coversWholeColumn
            ),
            from: owner
        )
        return state
    }

    private var pagedTable: PaginationState {
        PaginationState(totalRowCount: 5_000, pageSize: 1_000)
    }

    @Test("The readout draws nothing until there is a summary")
    func selectionSummaryReadoutDrawsOnlyWithASummary() {
        func width(of state: SelectionSummaryState) -> CGFloat {
            let host = NSHostingView(rootView: SelectionSummaryReadout(
                state: state,
                scopeNote: nil,
                isPopoverPresented: .constant(false)
            ))
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.width
        }

        #expect(width(of: SelectionSummaryState()) == 0)
        #expect(width(of: Self.publishedSummary()) > 0)
    }

    // Otherwise the bar would drop a tier every time a drag starts and return on the click that ends it.
    @Test("A selection summary adds nothing to the width the bar asks for")
    func selectionSummaryLeavesTheIdealWidthAlone() {
        let plain = makeBar(rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: .data, pagination: pagedTable)
        let summarized = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: pagedTable,
            selectionSummary: Self.publishedSummary(coversWholeColumn: true)
        )
        #expect(summarized.model.controls.showsSelectionSummary)
        #expect(idealWidth(of: summarized) == idealWidth(of: plain))
    }

    @Test("A selection summary leaves the bar's height alone")
    func heightIsConstantWithASelectionSummary() {
        let plain = measuredHeight(of: makeBar(
            rowCount: 1_000, hasColumns: true, tabType: .table, viewMode: .data, pagination: pagedTable
        ))
        let summarized = measuredHeight(of: makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: pagedTable,
            selectionSummary: Self.publishedSummary()
        ))
        #expect(summarized == plain)
        #expect(summarized >= StatusBarChrome.height)
    }

    // Every element the readout zone can hold at once.
    @Test("A bar carrying every readout element is never wider than its host", arguments: statusBarHostWidths)
    func crowdedReadoutNeverExceedsItsHost(width: CGFloat) {
        let bar = makeBar(
            rowCount: 22,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: Self.estimatedPagination,
            statusMessage: Self.wordyDriverMessage,
            selectionSummary: Self.publishedSummary(),
            lastTiming: PluginQueryTiming(total: 3.421, firstRow: 0.012)
        )
        #expect(bar.model.controls.showsExactCountAction)
        #expect(bar.model.controls.showsSelectionSummary)
        #expect(bar.model.statusMessage != nil)
        expectFills(bar, at: width)
    }

    private func idealWidth(of bar: ResultStatusBar) -> CGFloat {
        let host = NSHostingView(rootView: bar)
        host.layoutSubtreeIfNeeded()
        return host.intrinsicContentSize.width
    }

    // Checked against `defaultDetailMinThickness`, not a literal that could drift from it.
    @Test("The narrowest tier fits the narrowest pane the window allows")
    func narrowestTierFitsTheNarrowestPane() {
        let pane = MainSplitViewController.defaultDetailMinThickness
        let bar = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        )
        expectFills(bar, at: pane)
    }

    // The grid shares a `VStack` with the bar, whose `.frame(maxWidth: .infinity)` reports its widest child.
    @Test("The content column around the bar is never wider than its host", arguments: statusBarHostWidths)
    func contentColumnNeverExceedsItsHost(width: CGFloat) {
        let bar = makeBar(
            rowCount: 1_000,
            hasColumns: true,
            tabType: .table,
            viewMode: .data,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        )
        let column = VStack(spacing: 0) {
            Color.clear
            bar
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        expectFills(column, at: width)
    }

    private func expectFills(_ content: some View, at width: CGFloat, sourceLocation: SourceLocation = #_sourceLocation) {
        let measured = measureFrame(of: content, at: width)
        #expect(measured.width == width, "the bar reported \(measured.width)pt inside a \(width)pt host", sourceLocation: sourceLocation)
        #expect(measured.minX == 0, "the bar was placed at \(measured.minX) instead of the host's leading edge", sourceLocation: sourceLocation)
    }

    // A marker view: SwiftUI draws these controls without child `NSView`s. `sizingOptions = []` mirrors `WorkspacePanes`.
    private func measureFrame(of content: some View, at width: CGFloat) -> CGRect {
        let box = StatusBarFrameBox()
        let host = NSHostingView(rootView: AnyView(content.overlay(StatusBarFrameProbe(box: box))))
        host.sizingOptions = []
        host.frame = NSRect(x: 0, y: 0, width: width, height: 240)
        host.layoutSubtreeIfNeeded()
        #expect(box.hostWidth == width, "the probe did not run inside a \(width)pt host")
        return box.frame ?? CGRect(x: CGFloat.nan, y: CGFloat.nan, width: CGFloat.nan, height: CGFloat.nan)
    }

    @Test("The find bar belongs to the grid it searches, unlike the filter panel")
    func findBarVisibilityByMode() {
        #expect(ResultsViewMode.data.showsFindBar)
        #expect(!ResultsViewMode.json.showsFindBar)
        #expect(!ResultsViewMode.chart.showsFindBar)
        #expect(!ResultsViewMode.structure.showsFindBar)

        for mode in [ResultsViewMode.data, .json, .chart, .structure] where mode.showsFindBar {
            #expect(mode.showsRowFilters, "a mode that finds must also filter")
        }
    }

    @Test("The bar with Export stays inside its host and keeps its height", arguments: statusBarHostWidths)
    func barWithExportFitsWithinHost(width: CGFloat) {
        let snapshot = StatusBarSnapshot(
            tabId: UUID(),
            tabType: .table,
            hasRows: true,
            hasColumns: true,
            rowCount: 1_000,
            hasTableName: true,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000),
            statusMessage: nil
        )
        let baseline = ResultStatusBar(
            model: ResultStatusModel(snapshot: snapshot, viewMode: .data, selectedRowCount: 0),
            snapshot: snapshot,
            paginationCallbacks: Self.paginationCallbacks,
            readoutCallbacks: Self.readoutCallbacks,
            execution: ExecutionReadout(
                tabId: UUID(),
                execution: TabExecutionRegistry(),
                lastTiming: PluginQueryTiming(total: 0.42),
                onCancel: {}
            ),
            selectionSummary: SelectionSummaryState(),
            isRefreshingSchema: false,
            resultSetMenu: ResultSetMenuModel(entries: [], activeOrdinal: 0, total: 0),
            resultSetActions: .none,
            onExport: nil
        )
        let bar = ResultStatusBar(
            model: ResultStatusModel(snapshot: snapshot, viewMode: .data, selectedRowCount: 0),
            snapshot: snapshot,
            paginationCallbacks: Self.paginationCallbacks,
            readoutCallbacks: Self.readoutCallbacks,
            execution: ExecutionReadout(
                tabId: UUID(),
                execution: TabExecutionRegistry(),
                lastTiming: PluginQueryTiming(total: 0.42),
                onCancel: {}
            ),
            selectionSummary: SelectionSummaryState(),
            isRefreshingSchema: false,
            resultSetMenu: ResultSetMenuModel(entries: [], activeOrdinal: 0, total: 0),
            resultSetActions: .none,
            onExport: {}
        )
        expectFills(bar, at: width)
        let withExportHeight = measuredHeight(of: bar)
        #expect(withExportHeight == measuredHeight(of: baseline))
        #expect(withExportHeight >= StatusBarChrome.height)
    }
}

@MainActor
private final class StatusBarFrameBox {
    var frame: CGRect?
    var hostWidth: CGFloat?
}

private struct StatusBarFrameProbe: NSViewRepresentable {
    let box: StatusBarFrameBox

    func makeNSView(context: Context) -> NSView { ProbeView(box: box) }

    func updateNSView(_ nsView: NSView, context: Context) {}

    private final class ProbeView: NSView {
        private let box: StatusBarFrameBox

        init(box: StatusBarFrameBox) {
            self.box = box
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) {
            fatalError("StatusBarFrameProbe does not support NSCoder init")
        }

        override func layout() {
            super.layout()
            guard let host = enclosingHostingView() else { return }
            let measured = convert(bounds, to: host)
            let hostWidth = host.bounds.width
            MainActor.assumeIsolated {
                box.frame = measured
                box.hostWidth = hostWidth
            }
        }

        private func enclosingHostingView() -> NSView? {
            var candidate: NSView? = self
            while let current = candidate {
                if String(describing: type(of: current)).contains("NSHostingView") { return current }
                candidate = current.superview
            }
            return nil
        }
    }
}
