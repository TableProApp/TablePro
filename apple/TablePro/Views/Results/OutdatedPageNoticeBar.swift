//
//  OutdatedPageNoticeBar.swift
//  TablePro
//

import SwiftUI

internal struct OutdatedPageNoticeBar: View {
    let tableName: String
    let onReload: @MainActor () -> Void
    let onDismiss: () -> Void

    var body: some View {
        NoticeBar(
            severity: .warning,
            message: String(format: String(localized: "The Structure of “%@” Changed"), tableName),
            detail: String(localized: "Reload to show its current columns."),
            actions: [PaneAction(String(localized: "Reload"), identifier: "outdated-page-reload", perform: onReload)],
            onDismiss: onDismiss
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("outdated-page-notice")
    }
}

#Preview {
    OutdatedPageNoticeBar(tableName: "orders", onReload: {}, onDismiss: {})
        .frame(width: 640)
}
