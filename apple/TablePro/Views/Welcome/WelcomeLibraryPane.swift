//
//  WelcomeLibraryPane.swift
//  TablePro
//

import SwiftUI

// No `.toolbar` or `.searchable` here: bridged into the window they cost the first frame about 100 ms.
internal struct WelcomeLibraryPane: View {
    @ObservedObject var viewModel: WelcomeViewModel

    var body: some View {
        VStack(spacing: 0) {
            WelcomeNoticeArea(resolveConflicts: { viewModel.presentTeamLibraryConflicts() })
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            viewModel.setUp()
        }
        .modifier(WelcomePresentations(vm: viewModel) { viewModel.focusList() })
    }

    @ViewBuilder
    private var content: some View {
        switch viewModel.listState {
        case .content:
            WelcomeOutlineView(viewModel: viewModel, revision: viewModel.outlineRevision)
        case .unreadable:
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Can't Read Your Connections"),
                message: viewModel.libraryReadFailure?.message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "welcome-unreadable-retry") {
                    viewModel.retryLibraryRead()
                },
                secondary: [PaneAction(String(localized: "Show in Finder"), identifier: "welcome-unreadable-reveal") {
                    viewModel.showLibraryInFinder()
                }]
            )))
        // New Connection and Open Sample Database sit beside the list, as Xcode leaves its empty recents list bare.
        case .firstRun:
            VStack(spacing: 0) {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "Connect to a Database"),
                    message: String(localized: "Add a server or open a database file. You can also try the sample database."),
                    systemImage: "cylinder.split.1x2",
                    secondary: importFromAppAction
                )))
                WelcomeGetStarted(access: AccountServices.shared.access)
                    .padding([.horizontal, .bottom], 24)
            }
        case .emptyProject(let project):
            EmptyStateView(
                icon: "cylinder.split.1x2",
                title: String(format: String(localized: "No Connections in %@"), project),
                description: String(localized: "Add a connection, or move one here from All Connections."),
                actionTitle: String(localized: "New Connection"),
                action: { WindowOpener.shared.openConnectionForm() }
            )
        case .noSearchMatch(let term):
            UnavailableStateView.search(text: term)
        case .noProjectSearchMatch(let term, let project):
            EmptyStateView(
                icon: "magnifyingglass",
                title: String(format: String(localized: "No results in %@"), project),
                description: String(format: String(localized: "No results for \"%@\"."), term),
                actionTitle: String(localized: "Search All Connections"),
                action: { viewModel.searchAllConnections() }
            )
        case .noFilterMatch:
            EmptyStateView(
                icon: "tag",
                title: String(localized: "No Matching Connections"),
                description: String(localized: "No connections have the selected tags."),
                actionTitle: String(localized: "Clear Filters"),
                action: { viewModel.clearTagFilters() }
            )
        }
    }

    // The one first-run action the pane beside the list does not offer as a button.
    private var importFromAppAction: [PaneAction] {
        guard viewModel.hasImportableApp else { return [] }
        return [PaneAction(String(localized: "Import from Other App…"), identifier: "welcome-empty-import-app") {
            viewModel.importConnectionsFromApp()
        }]
    }
}
