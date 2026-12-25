import SwiftUI

struct TableHealthFindingsPane: View {
    @ObservedObject var viewModel: TableHealthViewModel
    let databaseType: DatabaseType
    let actions: TableHealthActions

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            failureNotice
            if hasHeader {
                header
                Divider()
            }
            content
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var summary: String? {
        guard let summary = viewModel.currentCheck?.check.summary, !summary.isEmpty else { return nil }
        return summary
    }

    // In All Findings with rows on screen; with none, the empty state says it instead.
    private var failedChecks: Int {
        guard viewModel.scope == .all, viewModel.listState == .rows else { return 0 }
        return viewModel.failedCheckCount
    }

    private var hasHeader: Bool {
        summary != nil || !viewModel.notes.isEmpty
    }

    // The findings under it are the ones the last check that ran left.
    @ViewBuilder
    private var failureNotice: some View {
        if let failure = viewModel.checkFailure {
            NoticeBar(
                severity: .error,
                message: String(localized: "Couldn't Run the Check"),
                detail: RevealedText(failure).plainText,
                actions: [Self.tryAgain(retry)],
                detailLineLimit: 3
            )
            .accessibilityIdentifier("table-health-check-failed")
            Divider()
        } else if failedChecks > 0 {
            NoticeBar(
                severity: .error,
                message: Self.failedChecksTitle(failedChecks),
                detail: Self.failedChecksText(failedChecks),
                actions: [Self.tryAgain(retry)]
            )
            .accessibilityIdentifier("table-health-checks-failed")
            Divider()
        }
    }

    private func retry() {
        Task { await viewModel.refresh() }
    }

    private static func tryAgain(_ perform: @escaping @MainActor () -> Void) -> PaneAction {
        PaneAction(String(localized: "Try Again"), identifier: "table-health-checks-retry", perform: perform)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let summary {
                Text(verbatim: summary)
            }
            ForEach(viewModel.notes, id: \.self) { note in
                Label(note, systemImage: "info.circle")
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    @ViewBuilder
    private var content: some View {
        if let state = Self.state(
            for: viewModel.listState,
            tryAgain: retry,
            showIgnored: { viewModel.showIgnored = true }
        ) {
            StatePane(state)
        } else if viewModel.listState == .noResults {
            UnavailableStateView.search(text: viewModel.filterText)
        } else if viewModel.scope == .resolved {
            TableHealthResolvedTable(viewModel: viewModel)
        } else {
            TableHealthFindingsTable(viewModel: viewModel, databaseType: databaseType, actions: actions)
        }
    }

    // Nil for rows, and for a search with no match, which has the system's own view.
    static func state(
        for listState: TableHealthListState,
        tryAgain: @escaping @MainActor () -> Void,
        showIgnored: @escaping @MainActor () -> Void
    ) -> PaneState? {
        let tryAgainAction = Self.tryAgain(tryAgain)
        let showIgnoredAction = PaneAction(String(localized: "Show Ignored"), perform: showIgnored)
        switch listState {
        case .rows, .noResults:
            return nil
        case .noFindings(let description):
            return .empty(PaneState.Empty(
                title: String(localized: "No Findings"),
                message: description.isEmpty ? nil : description,
                systemImage: "checkmark.circle"
            ))
        case .skipped(let reason):
            return .unavailable(PaneState.Unavailable(
                title: String(localized: "Check Skipped"),
                message: reason,
                systemImage: "info.circle"
            ))
        case .failed(let message):
            return .failed(PaneState.Failure(
                title: String(localized: "Couldn't Run the Check"),
                message: message,
                primary: tryAgainAction
            ))
        case .ignoredHidden(let count):
            return .empty(PaneState.Empty(
                title: String(localized: "No Findings"),
                message: hiddenIgnoredText(count),
                systemImage: "eye.slash",
                primary: showIgnoredAction
            ))
        case .someChecksFailed(let failed, let hiddenIgnored):
            let lines = [failedChecksText(failed)] + (hiddenIgnored > 0 ? [hiddenIgnoredText(hiddenIgnored)] : [])
            return .failed(PaneState.Failure(
                title: failedChecksTitle(failed),
                message: lines.joined(separator: "\n"),
                primary: tryAgainAction,
                secondary: hiddenIgnored > 0 ? [showIgnoredAction] : []
            ))
        case .noResolved:
            return .empty(PaneState.Empty(
                title: String(localized: "No Resolved Findings"),
                message: String(localized: "A finding moves here when a refresh no longer reports it."),
                systemImage: "clock.arrow.circlepath"
            ))
        }
    }

    private static func failedChecksTitle(_ count: Int) -> String {
        count == 1 ? String(localized: "Couldn't Run a Check") : String(localized: "Couldn't Run Some Checks")
    }

    // Two keys rather than inflection markup, which a plain String does not resolve.
    private static func failedChecksText(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 check could not run. Select it to see why.")
            : String(format: String(localized: "%@ checks could not run. Select one to see why."), count.formatted())
    }

    private static func hiddenIgnoredText(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 ignored finding hidden.")
            : String(format: String(localized: "%@ ignored findings hidden."), count.formatted())
    }
}
