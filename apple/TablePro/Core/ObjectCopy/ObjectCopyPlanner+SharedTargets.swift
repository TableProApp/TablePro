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

    // The claims whose key another claim shares: one from another scope, or one in the same scope whose table is
    // not the same name in another case. Within a scope a case difference alone is two tables the source already
    // keeps apart; a Unicode form, Kelvin `\u{212A}` beside `K` say, is one a collation can make one table of.
    nonisolated static func sharedClaims(_ claims: [(scope: Int, key: String, table: String)]) -> Set<Int> {
        let grouped = Dictionary(grouping: claims.indices) { claims[$0].key }
        var shared: Set<Int> = []
        for indices in grouped.values where indices.count > 1 {
            let scopes = Set(indices.map { claims[$0].scope })
            let first = claims[indices[0]].table
            if scopes.count > 1 || indices.contains(where: { !sameFolded(claims[$0].table, first) }) {
                shared.formUnion(indices)
            }
        }
        return shared
    }

    // A view, routine or trigger's target claim: the family the target keeps it in, its name, signature and owner,
    // folded as `targetClaimKey` folds a table. Two scopes that land in one schema each matched or created its `v`.
    nonisolated static func definitionClaimKey(
        endpoint: String, schema: String?, selection: ObjectCopySelection, routinesShareOneNamespace: Bool
    ) -> String {
        [
            CatalogName(endpoint).exactKey,
            CatalogName(schema ?? "").exactKey,
            family(of: selection.kind, routinesShareOneNamespace: routinesShareOneNamespace),
            selection.name.lowercased(),
            (selection.signature ?? "").lowercased(),
            (selection.owner ?? "").lowercased(),
        ].joined(separator: "\u{1F}")
    }

    // The target triggers on a replaced table that no step puts back: dropping a table drops its triggers.
    nonisolated static func removedTriggers(
        on table: String,
        schema: String?,
        in target: ObjectCopyTargetObjects,
        recreated: Set<ObjectCopySelection>
    ) -> [ObjectCopySelection] {
        // Folded while one relation answers the fold, as SQLite keeps a trigger's `ON orders` beside table `Orders`;
        // by bytes once two do, as PostgreSQL keeps `Orders` and `orders` apart.
        let folds = target.relationCount(folding: table) <= 1
        return target.triggers(onFolded: table).filter { object in
            guard let owner = object.owner, folds ? sameFolded(owner, table) : CatalogName.same(owner, table)
            else { return false }
            let sameSchema = schema == nil || object.schema == nil || CatalogName.same(object.schema, schema)
            return sameSchema && !recreated.contains(object)
        }
    }

    // What the review says about a replaced table's triggers: those it removes, or that it may remove some.
    nonisolated static func triggerRemovalNote(removing triggers: [ObjectCopySelection], unlisted: Bool) -> String? {
        if !triggers.isEmpty {
            return String(
                format: String(localized: "Replacing it removes its triggers in the target, which this copy does not put back: %@."),
                triggers.map(\.name).joined(separator: ", ")
            )
        }
        guard unlisted else { return nil }
        return String(
            localized: "The target's triggers could not be listed, so replacing it may remove triggers this copy does not put back."
        )
    }
}
