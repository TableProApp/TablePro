//
//  VersionHistoryTabView.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProTheme

internal struct VersionHistoryTabView: View {
    let tabId: UUID
    let databaseType: DatabaseType
    let exportFileName: String

    @StateObject private var viewModel: VersionHistoryViewModel

    init(
        tabId: UUID,
        subject: VersionHistorySubject,
        databaseType: DatabaseType,
        exportFileName: String
    ) {
        self.tabId = tabId
        self.databaseType = databaseType
        self.exportFileName = exportFileName
        _viewModel = StateObject(wrappedValue: VersionHistoryFactory.makeViewModel(for: subject))
    }

    var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .themeBackground(.windowBackdrop, native: Color(nsColor: .textBackgroundColor))
            .task { await viewModel.loadList() }
            .onReceive(AppEvents.shared.tabRefreshRequested) { requestedTabId in
                guard requestedTabId == tabId else { return }
                viewModel.reload()
            }
    }

    @ViewBuilder
    private var content: some View {
        switch viewModel.listState {
        case .failed(let message):
            UnavailableStateView {
                Label(String(localized: "History Unavailable"), systemImage: "clock.arrow.circlepath")
            } description: {
                Text(message)
            } actions: {
                Button(String(localized: "Try Again")) { viewModel.reload() }
            }
        case .loading where viewModel.page.entries.isEmpty:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        default:
            AutosavingSplitView(
                autosaveName: "com.TablePro.versionHistory.listDetail",
                primaryMinimum: 220,
                secondaryMinimum: 360,
                primaryThicknessFraction: 0.3,
                primaryAutomaticMaximum: 360
            ) {
                VersionHistoryListPane(viewModel: viewModel)
            } secondary: {
                // The split hosts each pane in a root of its own, which the environment does not reach.
                VersionHistoryDetailPane(
                    viewModel: viewModel,
                    databaseType: databaseType,
                    exportFileName: exportFileName
                )
                .environment(\.shownCodeTabId, tabId)
            }
        }
    }
}
