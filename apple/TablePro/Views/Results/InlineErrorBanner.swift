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
    var onFixWithAI: (@MainActor () -> Void)?
    var onShowDetails: (@MainActor () -> Void)?
    var onDismiss: (() -> Void)?

    var body: some View {
        NoticeBar(
            severity: .error,
            message: title,
            detail: RevealedText(message).plainText,
            actions: actions,
            detailLineLimit: detailLineLimit,
            detailIdentifier: "query-error-message",
            onDismiss: onDismiss
        )
    }

    private var actions: [PaneAction] {
        var actions: [PaneAction] = []
        if let onFixWithAI {
            actions.append(PaneAction(String(localized: "Fix with AI"), identifier: "query-error-fix-with-ai", perform: onFixWithAI))
        }
        if let onShowDetails {
            actions.append(PaneAction(String(localized: "Show Details"), identifier: "query-error-show-details", perform: onShowDetails))
        } else {
            actions.append(NoticeCopyAction.make(String(localized: "Copy"), text: message, identifier: "query-error-copy"))
        }
        return actions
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
            onFixWithAI: {},
            onDismiss: {}
        )
    }
    .frame(width: 600)
}
