import AppKit
import SwiftUI

// Status readout, selection summary, timing, paging and a direct Export button for populated results.
struct ResultStatusBar: View {
    let model: ResultStatusModel
    let snapshot: StatusBarSnapshot
    let paginationCallbacks: PaginationCallbacks
    let readoutCallbacks: ResultReadoutCallbacks
    let execution: ExecutionReadout
    // Held, not observed: only the readout inside the report slot re-renders when it changes.
    let selectionSummary: SelectionSummaryState
    let isRefreshingSchema: Bool
    // Empty unless the tab holds exactly one result: two or more are chosen from the tab row above the result.
    let resultSetMenu: ResultSetMenuModel
    let resultSetActions: ResultSetActions
    var onExport: (() -> Void)?

    @State private var revealedExecutionTabId: UUID?
    @State private var showSelectionSummaryPopover = false
    @State private var showReadoutPopover = false

    var body: some View {
        ViewThatFits(in: .horizontal) {
            row(.regular)
            row(.compact)
        }
        .loadingRevealGate(
            for: execution.tabId,
            isActive: execution.isExecuting,
            activeSince: execution.startedAt,
            revealedSubject: $revealedExecutionTabId
        )
        .statusBarChrome()
        .onChange(of: snapshot.tabId) { _ in
            showSelectionSummaryPopover = false
            showReadoutPopover = false
        }
    }

    // `ViewThatFits` measures each row and mounts the first that fits.
    @ViewBuilder
    private func row(_ tier: StatusBarTier) -> some View {
        let presentation = ResultStatusPresentation(tier: tier)
        HStack(spacing: StatusBarChrome.clusterSpacing) {
            if !resultSetMenu.isEmpty {
                ResultSetMenu(
                    model: resultSetMenu,
                    isSpelledOut: presentation.resultSetMenuIsSpelledOut,
                    actions: resultSetActions
                )
            }
            if model.controls.showsReadout || model.controls.showsExecution {
                readoutCluster
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            } else {
                Spacer(minLength: 0)
            }
            if model.controls.showsPagination {
                paginationControls
                    .fixedSize()
            }
            if let onExport, snapshot.hasRows, model.controls.showsReadout {
                exportButton(isSpelledOut: presentation.resultSetMenuIsSpelledOut, action: onExport)
            }
        }
    }

    private func exportButton(isSpelledOut: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            if isSpelledOut {
                Label(String(localized: "Export…"), systemImage: "square.and.arrow.up")
                    .labelStyle(.titleAndIcon)
            } else {
                Image(systemName: "square.and.arrow.up")
                    .accessibilityLabel(String(localized: "Export Results…"))
            }
        }
        .buttonStyle(.bordered)
        .controlSize(.small)
        .fontWeight(.medium)
        .foregroundStyle(.primary)
        .fixedSize()
        .help(String(localized: "Export Results…"))
        .accessibilityIdentifier("result-status-export")
    }

    // Takes the bar's slack; the clusters on either side keep their intrinsic widths.
    private var readoutCluster: some View {
        ReadoutZoneLayout(spacing: StatusBarChrome.clusterSpacing, sentenceIdealWidth: StatusBarLayoutMetrics.readoutIdealWidth) {
            HStack(spacing: Self.readoutSpacing) {
                if model.controls.showsReadout {
                    readoutSentence
                }
            }
            HStack(spacing: StatusBarChrome.clusterSpacing) {
                if model.controls.showsSelectionSummary {
                    SelectionSummaryReadout(
                        state: selectionSummary,
                        scopeNote: selectionSummaryScopeNote,
                        isPopoverPresented: $showSelectionSummaryPopover
                    )
                }
                if model.controls.showsReadout {
                    readoutMessage
                }
                executionReport
                if model.controls.showsReadout, isRefreshingSchema, !executionOwnsSpinner {
                    DelayedProgressIndicator(isActive: true)
                        .accessibilityLabel(String(localized: "Refreshing"))
                }
            }
        }
    }

    @ViewBuilder
    private var readoutSentence: some View {
        if model.controls.showsLoadingMore {
            StatusLine(String(localized: "Loading more rows…"))
        } else if model.readoutOffers.isEmpty {
            ResultStatusReadoutView(readout: model.readout, showsLoadingIndicator: !executionOwnsSpinner)
        } else {
            readoutButton
        }

        if model.controls.showsCountInProgress {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(String(localized: "Counting rows"))
        }
    }

    // The timing readout's pattern: a plain button on the figure, its popover offering what settles it.
    private var readoutButton: some View {
        Button {
            showReadoutPopover.toggle()
        } label: {
            ResultStatusReadoutView(readout: model.readout, showsLoadingIndicator: !executionOwnsSpinner)
        }
        .buttonStyle(.plain)
        .help(model.readoutOffers.map(\.note).joined(separator: " "))
        .accessibilityHint(String(localized: "Shows how to complete the row count"))
        .accessibilityIdentifier("result-status-readout")
        .popover(isPresented: $showReadoutPopover, arrowEdge: .top) {
            ResultReadoutPopover(offers: model.readoutOffers) { action in
                showReadoutPopover = false
                readoutCallbacks.perform(action)
            }
        }
    }

    @ViewBuilder
    private var readoutMessage: some View {
        if let statusMessage = model.statusMessage {
            // Truncates first, and `ReadoutZoneLayout` leaves it out of the ideal width, so no message changes the tier.
            Text(statusMessage)
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
                .layoutPriority(-1)
        }
    }

    @ViewBuilder
    private var executionReport: some View {
        let slot = ExecutionSlot(
            isOffered: model.controls.showsExecution,
            isRevealed: revealedExecutionTabId == execution.tabId,
            lastTiming: execution.lastTiming
        )
        if let report = slot.report {
            ExecutionIndicatorView(
                report: report,
                isExecuting: execution.isExecuting,
                startedAt: execution.startedAt,
                canStop: execution.canStop,
                onCancel: model.controls.showsStop ? execution.onCancel : nil
            )
        }
    }

    // The execution indicator spins from the moment it is revealed, so nothing else on the bar does then.
    private var executionOwnsSpinner: Bool {
        model.controls.showsExecution && execution.isExecuting
    }

    private var selectionSummaryScopeNote: String? {
        model.selectionSummaryCoversLoadedRowsOnly ? String(localized: "Covers the loaded rows only.") : nil
    }

    private static let readoutSpacing: CGFloat = 6

    // The tab id is passed, not applied as `.id()`, which rebuilt the cluster on every switch.
    private var paginationControls: some View {
        PaginationControlsView(
            pagination: snapshot.pagination,
            loadedRowCount: snapshot.fetchedRowCount,
            tabId: snapshot.tabId,
            showsPageNavigation: model.controls.showsPageNavigation,
            maximumPageSize: snapshot.paginationCapability.maximumRows,
            callbacks: paginationCallbacks
        )
    }
}

// Reports a constant ideal width for the sentence, so `ViewThatFits` never changes tier over the words; the report truncates first.
private struct ReadoutZoneLayout: Layout {
    let spacing: CGFloat
    let sentenceIdealWidth: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let sizes = slotSizes(width: proposal.width, height: proposal.height, subviews: subviews)
        let height = sizes.map(\.height).max() ?? 0
        guard proposal.width != nil else {
            return CGSize(width: sentenceIdealWidth, height: height)
        }
        return CGSize(width: span(of: sizes.map(\.width)), height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let sizes = slotSizes(width: bounds.width, height: bounds.height, subviews: subviews)
        var x = bounds.minX
        for (subview, size) in zip(subviews, sizes) where size.width > 0 {
            subview.place(
                at: CGPoint(x: x, y: bounds.midY),
                anchor: .leading,
                proposal: ProposedViewSize(width: size.width, height: bounds.height)
            )
            x += size.width + spacing
        }
    }

    private func slotSizes(width: CGFloat?, height: CGFloat?, subviews: Subviews) -> [CGSize] {
        guard let width, subviews.count == 2 else {
            return subviews.map { $0.sizeThatFits(ProposedViewSize(width: nil, height: height)) }
        }
        let sentence = subviews[0], report = subviews[1]
        let sentenceIdeal = sentence.sizeThatFits(ProposedViewSize(width: nil, height: height)).width
        let reportIdeal = report.sizeThatFits(ProposedViewSize(width: nil, height: height)).width
        let reportFloor = report.sizeThatFits(ProposedViewSize(width: 0, height: height)).width
        let gap = sentenceIdeal > 0 && reportIdeal > 0 ? spacing : 0

        let sentenceWidth = min(sentenceIdeal, max(0, width - gap - reportFloor))
        let reportWidth = max(reportFloor, width - gap - sentenceWidth)
        return [
            sentence.sizeThatFits(ProposedViewSize(width: sentenceWidth, height: height)),
            report.sizeThatFits(ProposedViewSize(width: reportWidth, height: height)),
        ]
    }

    private func span(of widths: [CGFloat]) -> CGFloat {
        let drawn = widths.filter { $0 > 0 }
        return drawn.reduce(0, +) + spacing * CGFloat(max(0, drawn.count - 1))
    }
}
