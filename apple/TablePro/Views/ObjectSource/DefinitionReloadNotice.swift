//
//  DefinitionReloadNotice.swift
//  TablePro
//

import SwiftUI

// Over a definition whose reload failed: the text under it is the last one read, so it says why it may be out of date.
struct DefinitionReloadNotice: View {
    let reason: String
    let onRetry: @MainActor () -> Void

    var body: some View {
        VStack(spacing: 0) {
            NoticeBar(
                severity: .error,
                message: String(localized: "Couldn't Reload the Definition"),
                detail: RevealedText(reason).plainText,
                actions: [
                    PaneAction(String(localized: "Try Again"), identifier: "definition-reload-retry", perform: onRetry),
                ],
                detailLineLimit: 3,
                detailIdentifier: "definition-reload-error"
            )
            Divider()
        }
        .valueStandInBackground()
    }
}
