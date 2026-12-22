//
//  ObjectCopyPlanner+SharedTargets.swift
//  TablePro
//

import Foundation

// The keys `refuseSharedTargets` compares: which target table each draft lands on, across every source scope.
extension ObjectCopyPlanner {
    // Case folded, and the table compared as String compares, so a key also holds café composed beside café
    // decomposed: a server whose collation equates them makes one table of the two. Refusing both on one that does
    // not costs a copy, never a table.
    nonisolated static func targetClaimKey(endpoint: String, schema: String?, table: String) -> String {
        [CatalogName(endpoint).exactKey, CatalogName(schema ?? "").exactKey, table.lowercased()]
            .joined(separator: "\u{1F}")
    }

    // The claims whose key another claim shares: one from another scope, or one in the same scope spelled in
    // another Unicode form. Within a scope a case difference alone is two tables the source already keeps apart.
    nonisolated static func sharedClaims(_ claims: [(scope: Int, key: String)]) -> Set<Int> {
        let grouped = Dictionary(grouping: claims.indices) { claims[$0].key }
        var shared: Set<Int> = []
        for indices in grouped.values where indices.count > 1 {
            let scopes = Set(indices.map { claims[$0].scope })
            let spellings = Set(indices.map { CatalogName(claims[$0].key).exactKey })
            if scopes.count > 1 || spellings.count > 1 {
                shared.formUnion(indices)
            }
        }
        return shared
    }
}
