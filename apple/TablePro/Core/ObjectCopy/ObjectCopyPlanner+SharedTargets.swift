//
//  ObjectCopyPlanner+SharedTargets.swift
//  TablePro
//

import Foundation

// The keys `refuseSharedTargets` compares: which target table each draft lands on, across every source scope.
extension ObjectCopyPlanner {
    // Case folded: a server that folds names puts `Orders` and `orders` in one table, and refusing both on one that
    // does not costs a copy, never a table.
    nonisolated static func targetClaimKey(endpoint: String, schema: String?, table: String) -> String {
        [endpoint, schema ?? "", table.lowercased()].map { CatalogName($0).exactKey }.joined(separator: "\u{1F}")
    }

    // The claims whose key a claim from another scope shares.
    nonisolated static func sharedClaims(_ claims: [(scope: Int, key: String)]) -> Set<Int> {
        let grouped = Dictionary(grouping: claims.indices) { claims[$0].key }
        var shared: Set<Int> = []
        for indices in grouped.values where Set(indices.map { claims[$0].scope }).count > 1 {
            shared.formUnion(indices)
        }
        return shared
    }
}
