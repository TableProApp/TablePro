//
//  InlineErrorBanner.swift
//  TablePro
//

import SwiftUI

// A failure over content that stays on screen: the error notice with the failure's own words, kept selectable.
struct InlineErrorBanner: View {
    let message: String
    var title = String(localized: "Couldn't Run the Statement")
    var detailLineLimit = 3
    var steps = QueryFailureSteps()
    // Said under the failure when what the banner sits over is still the last run's.
    var keepsPreviousResult = false
    var onDismiss: (() -> Void)?

    var body: some View {
        NoticeBar(
            severity: .error,
            message: title,
            detail: RevealedText(message).plainText,
            note: keepsPreviousResult ? QueryResultStates.previousResult : nil,
            actions: actions,
            detailLineLimit: detailLineLimit,
            detailIdentifier: "query-error-message",
            onDismiss: onDismiss
        )
    }

    private var actions: [PaneAction] {
        guard steps.showDetails == nil else { return steps.all }
        return steps.all + [NoticeCopyAction.make(String(localized: "Copy"), text: message, identifier: "query-error-copy")]
    }
}

#Preview {
    VStack(spacing: 0) {
        InlineErrorBanner(message: "near \"Album\": syntax error", onDismiss: {})
        InlineErrorBanner(
            message: String(
                repeating: "ERROR 1064 (42000): You have an error in your SQL syntax near this token. ",
                count: 8
            ),
            steps: QueryFailureSteps(fixWithAI: {}, showInEditor: {}, showDetails: {}),
            keepsPreviousResult: true,
            onDismiss: {}
        )
    }
    .frame(width: 600)
}
