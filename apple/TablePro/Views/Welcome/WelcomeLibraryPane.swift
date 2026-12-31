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
                title: String(localized: "Couldn't Read Your Connections"),
                message: viewModel.libraryReadFailure?.message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "welcome-unreadable-retry") {
                    viewModel.retryLibraryRead()
                },
                secondary: [PaneAction(String(localized: "Show in Finder"), identifier: "welcome-unreadable-reveal") {
                    viewModel.showLibraryInFinder()
                }]
            )))
        case .firstRun:
            VStack(spacing: 0) {
                firstRunState
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxHeight: .infinity)
                // A short window drops Get Started, whose shortcuts each have a home in the menus or Settings. The
                // state's own actions stay the same views, so keyboard focus survives the resize.
                ViewThatFits(in: .vertical) {
                    WelcomeGetStarted(access: AccountServices.shared.access)
                        .padding([.horizontal, .bottom], 24)
                    Color.clear.frame(width: 0, height: 0)
                }
                .layoutPriority(1)
            }
        case .emptyProject(let project):
            StatePane(.empty(PaneState.Empty(
                title: String(format: String(localized: "No Connections in %@"), project),
                message: String(localized: "Add a connection, or move one here from All Connections."),
                systemImage: "cylinder.split.1x2",
                primary: PaneAction(String(localized: "New Connection")) { WindowOpener.shared.openConnectionForm() }
            )))
        case .emptyVault(let vault, let canWrite):
            StatePane(.empty(PaneState.Empty(
                title: String(format: String(localized: "No Connections in %@"), vault),
                message: canWrite
                    ? String(localized: "To share one, select it in All Connections and choose Share > Publish to Team Library.")
                    : String(localized: "Nobody has shared a connection here yet."),
                systemImage: "person.2",
                primary: canWrite
                    ? PaneAction(String(localized: "Show All Connections")) { viewModel.selectProject(nil) }
                    : nil
            )))
        case .noSearchMatch(let term):
            UnavailableStateView.search(text: term)
        case .noProjectSearchMatch(let term, let project):
            StatePane(.empty(PaneState.Empty(
                title: String(format: String(localized: "No results in %@"), project),
                message: String(format: String(localized: "No results for “%@”."), term),
                systemImage: "magnifyingglass",
                primary: PaneAction(String(localized: "Search All Connections")) { viewModel.searchAllConnections() }
            )))
        case .noFilterMatch:
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Matching Connections"),
                message: String(localized: "No connections have the selected tags."),
                systemImage: "tag",
                primary: PaneAction(String(localized: "Clear Filters")) { viewModel.clearTagFilters() }
            )))
        }
    }

    private var firstRunState: some View {
        StatePane(.empty(PaneState.Empty(
            title: String(localized: "Connect to a Database"),
            message: String(localized: "Add a server or open a database file. You can also try the sample database."),
            systemImage: "cylinder.split.1x2",
            primary: WelcomeFirstRunAction.primary(isActionsPanelHidden: viewModel.isActionsPanelHidden)
                .map(firstRunAction),
            secondary: WelcomeFirstRunAction.secondary(
                isActionsPanelHidden: viewModel.isActionsPanelHidden,
                hasImportableApp: viewModel.hasImportableApp
            ).map(firstRunAction)
        )))
    }

    private func firstRunAction(_ action: WelcomeFirstRunAction) -> PaneAction {
        switch action {
        case .newConnection:
            PaneAction(String(localized: "New Connection…"), identifier: action.identifier) {
                WindowOpener.shared.openConnectionForm()
            }
        case .openSample:
            PaneAction(String(localized: "Open Sample Database"), identifier: action.identifier) {
                viewModel.openSampleDatabase()
            }
        case .importFromApp:
            PaneAction(String(localized: "Import from Another App…"), identifier: action.identifier) {
                viewModel.importConnectionsFromApp()
            }
        }
    }
}
