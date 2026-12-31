//
//  QueryMoveNoticeBar.swift
//  TablePro
//

import SwiftUI

// The first move only a person can settle; the next one follows it.
internal struct QueryMoveNoticeBar: View {
    @ObservedObject private var library = TeamLibrary.shared
    let showDetails: (QueryMoveEntry) -> Void

    init(showDetails: @escaping (QueryMoveEntry) -> Void) {
        self.showDetails = showDetails
    }

    var body: some View {
        if let entry = library.moves.needingPerson.first {
            NoticeBar(
                severity: .warning,
                message: QueryMoveText.notice(for: entry),
                actions: [
                    PaneAction(String(localized: "Details…"), identifier: "query-move-details") {
                        showDetails(entry)
                    }
                ],
                messageLineLimit: 3,
                stacksActions: true
            )
            .accessibilityIdentifier("query-move-notice")
        }
    }
}

// A row of My Queries with where its move stands.
internal struct QueryMoveMarked<Row: View>: View {
    let mark: QueryMoveMark?
    @ViewBuilder let row: Row

    var body: some View {
        if let mark {
            HStack(spacing: 6) {
                row
                Text(QueryMoveText.label(for: mark))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .accessibilityElement(children: .combine)
        } else {
            row
        }
    }
}
