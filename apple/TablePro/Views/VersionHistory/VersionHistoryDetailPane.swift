//
//  VersionHistoryDetailPane.swift
//  TablePro
//

import SwiftUI

internal struct VersionHistoryDetailPane: View {
    @ObservedObject var viewModel: VersionHistoryViewModel
    let databaseType: DatabaseType
    let exportFileName: String

    @AppStorage(TextDiffLayout.preferenceKey, store: AppStorageEnvironment.shared.defaults)
    private var diffLayout: TextDiffLayout = .split

    var body: some View {
        VStack(spacing: 0) {
            VersionHistoryDetailHeader(viewModel: viewModel)
            Divider()
            detail
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private var detail: some View {
        switch viewModel.detailState {
        case .empty:
            UnavailableStateView(String(localized: "No Version Selected"), systemImage: "clock.arrow.circlepath")
        case .loading:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Version"),
                message: message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "version-history-detail-retry") {
                    viewModel.retryDetail()
                }
            )))
        case .loaded(let loaded):
            switch viewModel.displayMode {
            case .changes:
                VersionHistoryChangesView(
                    detail: loaded,
                    layout: diffLayout,
                    databaseType: databaseType,
                    exportFileName: exportFileName
                )
            case .content:
                VersionHistoryContentView(
                    content: loaded.content,
                    databaseType: databaseType,
                    exportFileName: exportFileName
                )
            }
        }
    }
}
