//
//  CatalogVisibility.swift
//  TablePro
//

import Foundation

// How much of one side its login is shown. A catalog leaves out what the login has no right to, without a word.
internal struct CatalogVisibility: Sendable, Equatable {
    internal enum Extent: Sendable, Equatable {
        case whole
        case partial
        // The engine has no question that tells. No drop is written, and a new table still is.
        case unknown
    }

    internal enum PartlyShown: Sendable, Equatable {
        case tables(Set<CatalogName>)
        case every
        case unknown
    }

    internal var tables: Extent
    internal var routines: Extent
    internal var triggers: Extent
    internal var partlyShown: PartlyShown

    internal static let whole = CatalogVisibility(
        tables: .whole, routines: .whole, triggers: .whole, partlyShown: .tables([])
    )
    internal static let unknown = CatalogVisibility(
        tables: .unknown, routines: .unknown, triggers: .unknown, partlyShown: .unknown
    )
    internal static let unanswered = CatalogVisibility(
        tables: .partial, routines: .partial, triggers: .partial, partlyShown: .every
    )

    internal func extent(of kind: CompareObjectKind) -> Extent {
        switch kind {
        case .table, .view, .materializedView, .sequence: tables
        case .procedure, .function: routines
        case .trigger: triggers
        }
    }

    internal func showsOnlyPart(of table: String) -> Bool {
        switch partlyShown {
        case .tables(let names): names.contains(CatalogName(table))
        case .every: true
        case .unknown: false
        }
    }
}
