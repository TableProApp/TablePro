//
//  QueryFailureSteps.swift
//  TablePro
//

import Foundation

// What a failed run offers next, the same in the pane and in the banner. A step left nil is not offered.
struct QueryFailureSteps {
    var tryAgain: (@MainActor () -> Void)?
    var fixWithAI: (@MainActor () -> Void)?
    var showInEditor: (@MainActor () -> Void)?
    var editFilter: (@MainActor () -> Void)?
    var showDetails: (@MainActor () -> Void)?

    // Only a step that can fix the failure is prominent; the others look at it.
    var primary: PaneAction? {
        if let tryAgain {
            return PaneAction(String(localized: "Try Again"), identifier: "query-error-try-again", perform: tryAgain)
        }
        guard let fixWithAI else { return nil }
        return PaneAction(
            String(localized: "Fix with AI"), systemImage: "sparkles", identifier: "query-error-fix-with-ai", perform: fixWithAI
        )
    }

    var secondary: [PaneAction] {
        [
            showInEditor.map {
                PaneAction(String(localized: "Show in Editor"), identifier: "query-error-show-in-editor", perform: $0)
            },
            editFilter.map { PaneAction(String(localized: "Edit Filter"), identifier: "query-error-edit-filter", perform: $0) },
            showDetails.map { PaneAction(String(localized: "Show Details"), identifier: "query-error-show-details", perform: $0) },
        ].compactMap { $0 }
    }

    var all: [PaneAction] {
        (primary.map { [$0] } ?? []) + secondary
    }
}
