//
//  TableListingTabView.swift
//  TablePro
//

import SwiftUI

// Read-only and complete, so a header click sorts the rows on hand rather than re-running anything.
internal struct TableListingTabView: View {
    @ObservedObject var model: TableListingViewModel
    let databaseType: DatabaseType
    var onNewTable: (@MainActor @Sendable () -> Void)?

    var body: some View {
        content
            .task { model.loadIfNeeded() }
    }

    @ViewBuilder
    private var content: some View {
        switch model.state {
        case .idle, .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Listing tables…"))))
                .gridStandInBackground()
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't List the Tables"),
                message: message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "table-listing-retry") { model.reload() }
            )))
            .gridStandInBackground()
        case .loaded(let listing) where listing.rows.rows.isEmpty:
            emptyState(listing)
        case .loaded(let listing):
            VStack(spacing: 0) {
                if let notice = listing.notice {
                    NoticeBar(severity: .info, message: Self.noticeTitle(for: listing), detail: notice)
                    Divider()
                }
                rowsGrid
            }
        }
    }

    private func emptyState(_ listing: TableListing) -> some View {
        Group {
            if listing.isIncomplete {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "Nothing on This Page"),
                    message: listing.notice,
                    systemImage: "ellipsis.rectangle"
                )))
            } else {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "No Tables"),
                    message: String(localized: "Tables you create in this schema appear here."),
                    systemImage: "tablecells",
                    primary: onNewTable.map { action in
                        PaneAction(String(localized: "New Table…"), identifier: "table-listing-new-table", perform: action)
                    }
                )))
            }
        }
        .gridStandInBackground()
    }

    static func noticeTitle(for listing: TableListing) -> String {
        listing.isIncomplete
            ? String(localized: "Some Tables Aren't Listed")
            : String(localized: "Message from the Server")
    }

    private var rowsGrid: some View {
        DataGridView(model: model.grid.model)
            .onAppear { model.grid.model.configuration = Self.gridConfiguration(databaseType: databaseType) }
    }

    static func gridConfiguration(databaseType: DatabaseType) -> DataGridConfiguration {
        var configuration = DataGridConfiguration()
        configuration.accessibilityLabel = String(localized: "Tables")
        configuration.traits = DataGridEngineTraits(databaseType: databaseType)
        configuration.showRowNumbers = true
        configuration.supportsValueFilter = false
        configuration.appliesRowCopyFormat = true
        configuration.commands = [.freezeColumns, .displayAs]
        return configuration
    }
}
