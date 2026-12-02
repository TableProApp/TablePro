//
//  RedisKeyTreeRows.swift
//  TablePro
//

import Foundation

// A failed load is an error row: listing it as "No items" told the reader the database was empty when the server
// had refused to say.
internal enum RedisKeyTreeRows {
    internal enum SearchAnswer: Equatable {
        case match
        case noMatch
        case pending
    }

    // What the Keys section holds for a search. A failed load counts as a match: its error row is worth more than No Results.
    internal static func searchAnswer(for state: MetadataLoadState<RedisKeyTreeContent>, searchText: String) -> SearchAnswer {
        switch state {
        case .idle: return .noMatch
        case .loading: return .pending
        case .failed: return .match
        case .loaded(let content): return content.hasMatch(searchText: searchText) ? .match : .noMatch
        }
    }

    internal enum Row: Equatable {
        case status(DatabaseTreeNode.Status)
        case node(RedisKeyNode)
    }

    internal static func rows(for state: MetadataLoadState<RedisKeyTreeContent>, searchText: String) -> [Row] {
        switch state {
        case .idle:
            return []
        case .loading:
            return [.status(.loading)]
        case .failed(let message):
            return [.status(.error(message))]
        case .loaded(let content):
            let roots = content.displayNodes(searchText: searchText)
            guard !roots.isEmpty else { return [.status(.empty)] }
            var rows = roots.map(Row.node)
            if content.isTruncated {
                rows.append(.status(.truncated(RedisKeyTreeTruncation.message(limit: RedisKeyTreeViewModel.maxKeys))))
            }
            return rows
        }
    }
}
