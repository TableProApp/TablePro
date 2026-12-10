//
//  SQLPreviewSheet.swift
//  TablePro
//

import SwiftUI

// The filter bar's Preview Query: the WHERE clause the conditions build, read-only.
struct SQLPreviewSheet: View {
    let sql: String
    let databaseType: DatabaseType
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        DialogScaffold(
            String(localized: "WHERE Clause"),
            lead: String(localized: "The conditions in the filter bar, as the query sends them.")
        ) {
            if sql.isEmpty {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "No Conditions"),
                    message: String(localized: "Add a condition to the filter bar to build a WHERE clause."),
                    systemImage: "line.3.horizontal.decrease.circle"
                )))
                .frame(minHeight: 160)
            } else {
                CodeViewer(sql, databaseType: databaseType)
                    .frame(minHeight: 120, idealHeight: 200)
            }
        } auxiliary: {
            Button(String(localized: "Copy"), action: copyToClipboard)
                .disabled(sql.isEmpty)
        } actions: {
            Button(String(localized: "Done")) { dismiss() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
        }
        .fittedSheet(minWidth: 420, idealWidth: 520, minHeight: 260)
        .onExitCommand { dismiss() }
    }

    private func copyToClipboard() {
        ClipboardService.shared.writeText(sql)
        AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
    }
}
