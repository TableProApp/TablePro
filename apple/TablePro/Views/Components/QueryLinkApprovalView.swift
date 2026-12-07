//
//  QueryLinkApprovalView.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// A link from another app opens SQL in a tab and never runs it. It arrives over whatever the user was typing, so no
// button takes Return; Escape cancels.
internal struct QueryLinkApprovalView: View {
    internal static let width: CGFloat = 480
    internal static let keys = DialogFooterKeys(primaryTakesReturn: false)

    let connectionName: String
    let databaseType: DatabaseType
    let onDecide: (Bool) -> Void
    private let statements: [String]
    private let prepared: SQLReviewSheet.Prepared

    init(connectionName: String, sql: String, databaseType: DatabaseType, onDecide: @escaping (Bool) -> Void) {
        self.connectionName = connectionName
        self.databaseType = databaseType
        self.onDecide = onDecide
        statements = [sql]
        prepared = SQLReviewSheet.build(statements: [sql], databaseType: databaseType, verbatim: true)
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Open a Query from a Link?"),
            lead: String(
                format: String(localized: "A link wants to open this query on \"%@\". It opens in the editor and does not run."),
                connectionName
            )
        ) {
            SQLStatementPreview(prepared: prepared, databaseType: databaseType)
                .frame(height: SQLReviewSheet.statementHeight(
                    for: statements, width: Self.width - 2 * SQLReviewSheet.contentPadding
                ))
        } actions: {
            Button(String(localized: "Cancel"), role: .cancel) { onDecide(false) }
                .keyboardShortcut(for: Self.keys.cancel)
                .secondaryActionStyle()
                .accessibilityIdentifier("query-link-cancel")
            Button(String(localized: "Open in New Tab")) { onDecide(true) }
                .keyboardShortcut(for: Self.keys.primary)
                .primaryActionStyle()
                .accessibilityIdentifier("query-link-open")
        }
        .frame(width: Self.width)
    }
}
