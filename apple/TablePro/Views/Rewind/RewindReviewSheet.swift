//
//  RewindReviewSheet.swift
//  TablePro
//
//  What restoring a save would do, before it does it.
//
//  Every row says what will happen to it and why, including the ones that will be left alone,
//  because "3 of 5 rows will be restored" is only trustworthy if the other two are accounted for.
//

import SwiftUI
import TableProPluginKit
import TableProTheme

struct RewindReviewSheet: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    @Environment(\.dismiss) private var dismiss

    let plan: RewindPlan
    let onRestore: () async -> Void

    @State private var isApplying = false
    @State private var isShowingStatements = false

    var body: some View {
        DialogScaffold(String(localized: "Restore Previous Values"), lead: subtitle) {
            VStack(spacing: 8) {
                rowList
                if isShowingStatements {
                    statementList
                }
                Text(countSummary)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        } auxiliary: {
            Toggle(isOn: $isShowingStatements) {
                Text("Show SQL")
            }
            .toggleStyle(.checkbox)
            .disabled(plan.statements.isEmpty)
        } actions: {
            Button(String(localized: "Cancel")) {
                dismiss()
            }
            .keyboardShortcut(.cancelAction)
            .secondaryActionStyle()
            Button(String(localized: "Restore")) {
                isApplying = true
                Task {
                    await onRestore()
                    isApplying = false
                    dismiss()
                }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(!plan.canApply || isApplying)
        }
        .fittedSheet(minWidth: 560, idealWidth: 640, minHeight: 420, idealHeight: 520)
    }

    private var subtitle: String {
        String(
            format: String(
                localized: "%1$@, %2$@, saved %3$@. Triggers, audit rows and cascade deletes are not reversed."
            ),
            targetDescription,
            plan.record.summary,
            plan.record.capturedAt.formatted(date: .abbreviated, time: .shortened)
        )
    }

    // Names the database as well as the table: a restore reached from a history drawer scoped to
    // every connection is not necessarily aimed where the window is pointing.
    private var targetDescription: String {
        let target = plan.record.target
        guard !target.database.isEmpty else { return target.qualifiedName }
        return "\(target.database).\(target.qualifiedName)"
    }

    private var rowList: some View {
        Table(plan.rows) {
            TableColumn(String(localized: "Row")) { row in
                Text(row.keyDescription)
                    .font(themeEngine.valueFontSwiftUI)
                    .lineLimit(1)
            }
            TableColumn(String(localized: "Action")) { row in
                Text(row.actionDescription)
                    .lineLimit(1)
            }
            TableColumn(String(localized: "Outcome")) { row in
                Label {
                    Text(row.outcome.label)
                        .lineLimit(2)
                } icon: {
                    Image(systemName: icon(for: row.outcome))
                        .foregroundStyle(tint(for: row.outcome))
                }
            }
        }
        .accessibilityLabel(String(localized: "Rows"))
        .frame(minHeight: 160, maxHeight: .infinity)
    }

    private var statementList: some View {
        RewindStatementList(statements: plan.displayStatements)
            .frame(minHeight: 100, idealHeight: 140, maxHeight: 200)
            .valueWell(clipsContent: true)
    }

    private var countSummary: String {
        if plan.skippedCount == 0 {
            return ItemCountPhrase.rowsToRestore(plan.restorableCount)
        }
        return String(
            format: String(localized: "%1$d will be restored, %2$d left alone"),
            plan.restorableCount,
            plan.skippedCount
        )
    }

    private func icon(for outcome: RewindRowOutcome) -> String {
        switch outcome {
        case .willRestore:
            return "arrow.uturn.backward.circle.fill"
        case .alreadyRestored:
            return "checkmark.circle"
        case .changedSinceSave, .rowAlreadyPresent:
            return "exclamationmark.triangle.fill"
        case .rowMissing, .notReversible:
            return "minus.circle"
        }
    }

    private func tint(for outcome: RewindRowOutcome) -> Color {
        switch outcome {
        case .willRestore:
            return .accentColor
        case .alreadyRestored:
            return .secondary
        case .changedSinceSave, .rowAlreadyPresent:
            return NoticeSeverity.warning.tint
        case .rowMissing, .notReversible:
            return .secondary
        }
    }
}

internal struct RewindStatementList: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let statements: [String]

    internal var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(statements.enumerated()), id: \.offset) { _, statement in
                    Text(statement)
                        .font(Font(themeEngine.editorFonts.font))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .themeForeground(.editorText, native: .primary)
            .padding(12)
        }
        .themeBackground(.editorBackground, native: Color.clear)
    }
}
