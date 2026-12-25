import AppKit
import SwiftUI

// The navigator's results: where the search stands, then each table that holds the value and each that could not be
// searched, with its error. Return opens a match and retries a failure; Try Again under the summary retries every failure.
// A row's cells take no clicks (FieldDrivenList), so the Try Again button lives outside the list.
internal struct DatabaseSearchResultsView: View {
    @ObservedObject internal var session: DatabaseSearchSession
    internal let onOpen: (DatabaseSearchTableResult) -> Void

    internal var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            status
                .padding(.horizontal, 12)
                .padding(.bottom, 6)
            results
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private var status: some View {
        if session.step == .searching {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    ProgressView(value: session.progressFraction)
                        .progressViewStyle(.linear)
                        .controlSize(.small)
                    Button(String(localized: "Stop")) { session.stop() }
                        .controlSize(.small)
                        .accessibilityIdentifier("database-search-stop")
                }
                Text(DatabaseSearchSummary.progress(
                    current: session.currentTarget,
                    completed: session.completedCount,
                    total: session.totalCount
                ))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("database-search-progress")
        } else {
            VStack(alignment: .leading, spacing: 6) {
                Text(DatabaseSearchSummary.finished(
                    term: session.searchedOptions?.trimmedTerm ?? "",
                    matchedTables: session.matchedResults.count,
                    failedTables: session.failedResults.count,
                    completed: session.completedCount,
                    total: session.totalCount,
                    wasStopped: session.wasStopped
                ))
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("database-search-summary")
                if session.step == .finished, !session.failedResults.isEmpty {
                    Button(String(localized: "Try Again")) { session.retryFailures() }
                        .controlSize(.small)
                        .disabled(session.failedResults.allSatisfy { session.isRetrying($0.id) })
                        .accessibilityIdentifier("database-search-retry")
                }
            }
        }
    }

    @ViewBuilder
    private var results: some View {
        if session.listedResults.isEmpty {
            if session.step == .finished {
                UnavailableStateView {
                    Label(String(localized: "No Matches"), systemImage: "magnifyingglass")
                } description: {
                    Text("No searched column holds this value.")
                }
            } else {
                Spacer(minLength: 0)
            }
        } else {
            FieldDrivenList(
                sections: sections,
                selection: selectionBinding,
                accessibilityLabel: String(localized: "Results"),
                rowHeight: 40,
                usesSourceListStyle: true,
                onPrimaryAction: { id in act(on: id) },
                menuItems: { ids in menuItems(for: ids) },
                acceptsFocus: true,
                onCopyCommand: {
                    guard let id = session.selectedResultId, let result = result(id) else { return }
                    ClipboardService.shared.writeText(result.copyText)
                },
                accessibilityIdentifier: "database-search-results",
                row: { result in
                    DatabaseSearchResultRow(result: result, isRetrying: session.isRetrying(result.id))
                }
            )
        }
    }

    private var sections: [FieldDrivenListSection<DatabaseSearchTableResult>] {
        let failed = session.failedResults
        guard !failed.isEmpty else {
            return [FieldDrivenListSection(id: "matches", items: session.matchedResults)]
        }
        return [
            FieldDrivenListSection(id: "matches", title: String(localized: "Matches"), items: session.matchedResults),
            FieldDrivenListSection(id: "failed", title: String(localized: "Not Searched"), items: failed),
        ].filter { !$0.items.isEmpty }
    }

    private var selectionBinding: Binding<Set<String>> {
        Binding(
            get: { session.selectedResultId.map { [$0] } ?? [] },
            set: { session.selectedResultId = $0.first }
        )
    }

    private func result(_ id: String) -> DatabaseSearchTableResult? {
        session.results.first { $0.id == id }
    }

    private func act(on id: String) {
        guard let result = result(id) else { return }
        if result.match != nil {
            onOpen(result)
        } else if result.failure != nil, session.step == .finished {
            session.retry(id)
        } else {
            NSSound.beep()
        }
    }

    private func menuItems(for ids: Set<String>) -> [FieldDrivenMenuItem] {
        guard let id = ids.first, let result = result(id) else { return [] }
        if result.failure != nil {
            let copyError = FieldDrivenMenuItem(title: String(localized: "Copy Error")) {
                ClipboardService.shared.writeText(result.copyText)
            }
            guard session.step == .finished, !session.isRetrying(id) else { return [copyError] }
            return [
                FieldDrivenMenuItem(title: String(localized: "Try Again")) { session.retry(id) },
                .separator,
                copyError,
            ]
        }
        return [
            FieldDrivenMenuItem(title: String(localized: "Open")) { onOpen(result) },
            .separator,
            FieldDrivenMenuItem(title: String(localized: "Copy Name")) {
                ClipboardService.shared.writeText(result.copyText)
            },
        ]
    }
}

extension DatabaseSearchTableResult {
    // What Edit > Copy and the row's own copy command write: a match's table, or why a table could not be searched.
    internal var copyText: String {
        failure ?? target.displayName
    }
}

private struct DatabaseSearchResultRow: View {
    let result: DatabaseSearchTableResult
    let isRetrying: Bool

    var body: some View {
        HStack(alignment: .center, spacing: 6) {
            Image(systemName: result.failure == nil ? "tablecells" : "exclamationmark.triangle")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(result.target.displayName)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            Spacer(minLength: 4)
            trailing
        }
        .help(result.failure ?? "")
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var trailing: some View {
        if let match = result.match {
            Text(DatabaseSearchSummary.rowCount(match))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
        } else if isRetrying {
            ProgressView()
                .controlSize(.small)
        }
    }

    private var detail: String {
        if let failure = result.failure {
            return failure
        }
        guard let match = result.match else { return "" }
        return match.matchedColumns.joined(separator: ", ")
    }
}

internal enum DatabaseSearchSummary {
    internal static func progress(current: DatabaseSearchTarget?, completed: Int, total: Int) -> String {
        let counts = String(
            format: String(localized: "%1$@ of %2$@ tables"),
            completed.formatted(.number.grouping(.automatic)),
            total.formatted(.number.grouping(.automatic))
        )
        guard let current else { return counts }
        return String(format: String(localized: "Searching %1$@ (%2$@)"), current.displayName, counts)
    }

    internal static func rowCount(_ match: DatabaseSearchMatch) -> String {
        let count = match.rowCount.formatted(.number.grouping(.automatic))
        if match.isCapped {
            return String(format: String(localized: "%@+ rows"), count)
        }
        return match.rowCount == 1
            ? String(format: String(localized: "%@ row"), count)
            : String(format: String(localized: "%@ rows"), count)
    }

    internal static func finished(
        term: String,
        matchedTables: Int,
        failedTables: Int,
        completed: Int,
        total: Int,
        wasStopped: Bool
    ) -> String {
        let searched = wasStopped
            ? String(
                format: String(localized: "Stopped after %1$@ of %2$@ tables."),
                completed.formatted(.number.grouping(.automatic)),
                total.formatted(.number.grouping(.automatic))
            )
            : total == 1
                ? String(localized: "Searched 1 table.")
                : String(
                    format: String(localized: "Searched %@ tables."),
                    total.formatted(.number.grouping(.automatic))
                )
        let found = matchedTables == 1
            ? String(format: String(localized: "1 table holds “%@”."), term)
            : String(
                format: String(localized: "%1$@ tables hold “%2$@”."),
                matchedTables.formatted(.number.grouping(.automatic)),
                term
            )
        var parts = [searched, found]
        if failedTables > 0 {
            parts.append(failedTables == 1
                ? String(localized: "1 table could not be searched.")
                : String(
                    format: String(localized: "%@ tables could not be searched."),
                    failedTables.formatted(.number.grouping(.automatic))
                ))
        }
        return parts.joined(separator: " ")
    }
}
