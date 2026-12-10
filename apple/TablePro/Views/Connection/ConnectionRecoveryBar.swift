//
//  ConnectionRecoveryBar.swift
//  TablePro
//

import SwiftUI

internal struct ConnectionRecoveryBarContent: Equatable {
    let title: String
    let cause: String?
    let accessibilityLabel: String

    init(connectionName: String, progress: ConnectionRecoveryProgress) {
        let title = String(
            format: String(localized: "Reconnecting to %@ (%lld of %lld)"),
            connectionName,
            Int64(progress.attempt),
            Int64(progress.maxAttempts)
        )
        let cause = progress.cause.flatMap { $0.isEmpty ? nil : $0 }
        self.title = title
        self.cause = cause
        accessibilityLabel = cause.map { [title, $0].joined(separator: ", ") } ?? title
    }
}

// While the reconnect loop redials: the driver is kept, so the rows and tabs stay under it.
internal struct ConnectionRecoveryNotice: View {
    let content: ConnectionRecoveryBarContent
    let onCancel: @MainActor () -> Void

    var body: some View {
        NoticeBar(
            severity: .info,
            message: content.title,
            detail: content.cause,
            actions: [PaneAction(String(localized: "Cancel"), identifier: "connection-recovery-cancel", perform: onCancel)],
            showsProgress: true,
            detailLineLimit: 1
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connection-recovery-bar")
    }
}
