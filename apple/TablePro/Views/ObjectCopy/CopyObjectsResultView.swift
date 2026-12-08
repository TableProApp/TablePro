//
//  CopyObjectsResultView.swift
//  TablePro
//

import SwiftUI

// The shared transfer result. A stopped copy keeps what it already wrote, so it reports that rather than a verdict.
internal struct CopyObjectsResultView: View {
    internal let result: ObjectCopyRunResult
    internal let onDone: () -> Void

    internal var body: some View {
        TransferResultView(Self.transferResult(result), onDone: onDone) {
            notes
        } actions: {
            EmptyView()
        }
    }

    internal static func transferResult(_ result: ObjectCopyRunResult) -> TransferResult {
        let outcome: TransferResult.Outcome
        if result.cancelled {
            outcome = .stopped
        } else if result.failedCount > 0 {
            outcome = result.succeededCount > 0 ? .succeededWithIssues : .failed
        } else {
            outcome = .succeeded
        }
        let failures = result.failures.map { "\($0.outcome.selection.qualifiedName): \($0.outcome.error ?? "")" }
        let report = failures.joined(separator: "\n")
        return TransferResult(
            outcome: outcome,
            title: title(result),
            message: summary(result),
            details: failures.isEmpty ? nil : TransferResult.Details(shown: report, copied: report)
        )
    }

    @ViewBuilder
    private var notes: some View {
        if result.createdDatabase != nil || result.pendingInSessionTransaction || !result.warnings.isEmpty {
            // A copy of many tables can warn once per table, so the notes scroll and Done stays in view.
            ScrollView {
                notesList
            }
            .frame(maxHeight: 220)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("copy-objects-result")
        }
    }

    private var notesList: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let database = result.createdDatabase {
                Label(
                    String(format: String(localized: "Created the database %@."), database),
                    systemImage: "cylinder.split.1x2"
                )
                .foregroundStyle(.secondary)
            }
            if result.pendingInSessionTransaction {
                Label(
                    String(
                        localized: """
                            This copy ran inside the transaction already open on this \
                            connection. Commit it to keep the copy, or roll it back to \
                            discard it.
                            """
                    ),
                    systemImage: "clock.arrow.circlepath"
                )
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
            ForEach(Array(result.warnings.enumerated()), id: \.offset) { _, warning in
                NoticeLabel(warning, severity: .warning)
                    .textSelection(.enabled)
            }
        }
        .font(.callout)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private static func title(_ result: ObjectCopyRunResult) -> String {
        if result.cancelled { return String(localized: "Copy stopped") }
        if result.failedCount > 0 { return String(localized: "Copy finished with errors") }
        return String(localized: "Copy finished")
    }

    private static func summary(_ result: ObjectCopyRunResult) -> String {
        let objects = String(
            format: result.succeededCount == 1
                ? String(localized: "%@ object")
                : String(localized: "%@ objects"),
            result.succeededCount.formatted(.number.grouping(.automatic))
        )
        let rows = String(
            format: result.rowsCopied == 1
                ? String(localized: "%@ row")
                : String(localized: "%@ rows"),
            result.rowsCopied.formatted(.number.grouping(.automatic))
        )
        return String(format: String(localized: "%1$@, %2$@."), objects, rows)
    }
}
