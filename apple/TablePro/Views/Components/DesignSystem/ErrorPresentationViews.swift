//
//  ErrorPresentationViews.swift
//  TablePro
//

import SwiftUI
import TableProUIModels

extension PaneState {
    // The fix first, then the rest; the raw codes open in a sheet already showing them.
    @MainActor
    static func failed(
        _ presentation: ErrorPresentation,
        perform: @escaping @MainActor (RecoveryAction) -> Void
    ) -> PaneState {
        let actions = ErrorPresentationActions(presentation, perform: perform)
        return .failed(Failure(
            title: presentation.title,
            message: AlertHelper.errorInformativeText(
                message: presentation.message,
                recoverySuggestion: presentation.recoverySuggestion
            ),
            primary: actions.recovery.first,
            secondary: Array(actions.recovery.dropFirst()) + [actions.showDetails].compactMap { $0 }
        ))
    }
}

// A failure inside a pane that still shows content: the fix and the details, as a notice over it.
struct ErrorNoticeBar: View {
    let presentation: ErrorPresentation
    let perform: @MainActor (RecoveryAction) -> Void

    var body: some View {
        let actions = ErrorPresentationActions(presentation, perform: perform)
        NoticeBar(
            severity: .error,
            message: presentation.title,
            detail: presentation.message,
            actions: actions.all
        )
    }
}

@MainActor
struct ErrorPresentationActions {
    let recovery: [PaneAction]
    let showDetails: PaneAction?

    // Every fix, not only the first: a TLS failure offers Edit Connection and Try Again, and without details no sheet
    // offers the second.
    var all: [PaneAction] {
        recovery + [showDetails].compactMap { $0 }
    }

    init(_ presentation: ErrorPresentation, perform: @escaping @MainActor (RecoveryAction) -> Void) {
        recovery = presentation.actions.map { action in
            PaneAction(action.title, identifier: Self.identifier(for: action)) { perform(action) }
        }
        showDetails = presentation.offersDetails
            ? PaneAction(String(localized: "Show Details"), identifier: "error-show-details") {
                AlertHelper.showError(presentation, revealsDetails: true, perform: perform)
            }
            : nil
    }

    static func identifier(for action: RecoveryAction) -> String {
        switch action {
        case .retry: "error-retry"
        case .editConnection: "error-edit-connection"
        case .installPlugin: "error-install-plugin"
        case .openPluginSettings: "error-open-plugin-settings"
        case .openLocalNetworkSettings: "error-open-system-settings"
        case .showInFinder: "error-show-in-finder"
        case .changeSafeMode: "error-change-safe-mode"
        case .openMCPSettings: "error-open-mcp-settings"
        }
    }
}
