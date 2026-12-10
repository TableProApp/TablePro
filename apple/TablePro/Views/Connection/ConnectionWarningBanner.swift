//
//  ConnectionWarningBanner.swift
//  TablePro
//

import SwiftUI

// A server warning on a login that worked shows in place: nothing here acts on it, and the HIG keeps
// alerts for what needs a decision.
internal struct ConnectionWarningBanner: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        NoticeBar(
            severity: .warning,
            message: String(localized: "Connected with a Warning"),
            detail: message,
            actions: [NoticeCopyAction.make(String(localized: "Copy Warning"), text: message)],
            detailLineLimit: 3,
            onDismiss: onDismiss
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connection-warning-banner")
    }
}

#Preview {
    VStack(spacing: 0) {
        ConnectionWarningBanner(
            message: "ORA-28002: the password will expire within 7 days",
            onDismiss: {}
        )
        Spacer()
    }
    .frame(width: 640, height: 200)
}
