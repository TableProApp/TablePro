//
//  ToolbarScopeFit.swift
//  TablePro
//

import CoreGraphics

// Which scopes the toolbar's centre shows at a width. Narrowing, both names truncate to their floor, then the schema
// leaves with its chevron, then the database; the status never leaves. A scope squeezed below its floor would show its
// symbol with no name.
internal struct ToolbarScopeFit: Equatable, Sendable {
    internal struct Shown: Equatable, Sendable {
        internal let database: Bool
        internal let schema: Bool
    }

    internal static let empty = ToolbarScopeFit(natural: 0, spacing: 0, floor: 0, database: nil, schema: nil, separator: nil)

    private let roomForEveryScope: CGFloat
    private let roomForDatabase: CGFloat
    private let hasDatabase: Bool
    private let hasSchema: Bool

    // Widths as the area lays out with every scope it names at its natural width; nil for one it doesn't name.
    internal init(
        natural: CGFloat,
        spacing: CGFloat,
        floor: CGFloat,
        database: CGFloat?,
        schema: CGFloat?,
        separator: CGFloat?
    ) {
        let databaseSlack = max(0, (database ?? 0) - floor)
        let schemaSlack = max(0, (schema ?? 0) - floor)
        let schemaShare = [schema, separator].compactMap { $0 }.reduce(CGFloat(0)) { $0 + $1 + spacing }
        roomForEveryScope = natural - databaseSlack - schemaSlack
        roomForDatabase = natural - schemaShare - databaseSlack
        hasDatabase = database != nil
        hasSchema = schema != nil
    }

    internal func shown(at width: CGFloat) -> Shown {
        let schema = hasSchema && width >= roomForEveryScope
        let database = hasDatabase && width >= (schema ? roomForEveryScope : roomForDatabase)
        return Shown(database: database, schema: schema)
    }
}
