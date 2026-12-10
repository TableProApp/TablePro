import SwiftUI
import TableProUIModels

struct ServerDashboardView: View {
    @ObservedObject var viewModel: ServerDashboardViewModel

    private var unavailableState: PaneState? {
        guard viewModel.supportedPanels.isEmpty else { return nil }
        return .unavailable(PaneState.Unavailable(
            title: String(format: String(localized: "Not Available for %@"), viewModel.databaseType.rawValue),
            message: String(localized: "Server monitoring is not available for this database type."),
            systemImage: "gauge.low"
        ))
    }

    var body: some View {
        ToolScaffold(state: unavailableState) {
            DashboardPaneBar(viewModel: viewModel)
        } content: {
            ServerDashboardSplitView(viewModel: viewModel)
        }
        .background { WindowVisibilityReader { viewModel.windowVisibilityChanged($0) } }
        .onAppear { viewModel.startAutoRefresh() }
        .onDisappear { viewModel.stopAutoRefresh() }
        .messageAlert(Binding(
            get: {
                guard viewModel.showKillConfirmation, let session = viewModel.pendingKillSession else { return nil }
                return Self.terminateRequest(session, viewModel: viewModel)
            },
            set: { request in
                guard request == nil else { return }
                viewModel.showKillConfirmation = false
            }
        ))
        .messageAlert(Binding(
            get: {
                guard viewModel.showCancelConfirmation, let session = viewModel.pendingCancelSession else { return nil }
                return Self.stopQueryRequest(session, viewModel: viewModel)
            },
            set: { request in
                guard request == nil else { return }
                viewModel.showCancelConfirmation = false
            }
        ))
        .errorAlert(Binding(
            get: {
                viewModel.actionError.map {
                    ErrorPresentation(title: String(localized: "Couldn't Complete the Action"), message: RevealedText($0).plainText)
                }
            },
            set: { if $0 == nil { viewModel.actionError = nil } }
        ))
    }
}

// Both are commands the person chose on a session they picked, so the verb keeps Return (HIG Alerts, the Empty Trash
// rule) and Cancel stays the button that cancels.
extension ServerDashboardView {
    fileprivate static func terminateRequest(_ session: DashboardSession, viewModel: ServerDashboardViewModel) -> MessageAlertRequest {
        MessageAlertRequest.command(
            String(localized: "Terminate the Session?"),
            message: ServerDashboardViewModel.killConfirmationMessage(for: session),
            verb: String(localized: "Terminate"),
            id: "terminate-\(session.id)"
        ) {
            Task { await viewModel.executeKillSession() }
        }
    }

    fileprivate static func stopQueryRequest(_ session: DashboardSession, viewModel: ServerDashboardViewModel) -> MessageAlertRequest {
        MessageAlertRequest.command(
            String(localized: "Stop the Query?"),
            message: ServerDashboardViewModel.cancelConfirmationMessage(for: session),
            verb: String(localized: "Stop Query"),
            id: "stop-\(session.id)"
        ) {
            Task { await viewModel.executeCancelQuery() }
        }
    }
}
