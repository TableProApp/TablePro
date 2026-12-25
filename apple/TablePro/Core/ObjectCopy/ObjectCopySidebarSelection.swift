//
//  ObjectCopySidebarSelection.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// The rows selected in the sidebar, as one Copy To takes them. A copy reads one database and schema, so a selection
// across several keeps the browsed one, or the first by name when none of it is browsed.
internal struct ObjectCopySidebarSelection: Equatable {
    internal let database: String?
    internal let schema: String?
    internal let objects: [ObjectCopySelection]

    internal init?(_ refs: Set<DatabaseTreeTableRef>, browsedDatabase: String, browsedSchema: String?) {
        let scopes = Dictionary(grouping: refs) { ref in
            Scope(database: CatalogName(ref.database ?? browsedDatabase), schema: ref.qualifyingSchema.map { CatalogName($0) })
        }
        let browsed = [
            Scope(database: CatalogName(browsedDatabase), schema: browsedSchema.map { CatalogName($0) }),
            Scope(database: CatalogName(browsedDatabase), schema: nil)
        ]
        guard let scope = browsed.first(where: { scopes[$0] != nil }) ?? scopes.keys.min(by: Scope.isBefore) else {
            return nil
        }
        database = scope.database.text
        schema = scope.schema?.text
        objects = Self.copyable((scopes[scope] ?? []).sorted { $0.table.name < $1.table.name })
    }

    // Kinds a copy can write; a foreign, external or system table and a sequence are left out.
    internal static func copyable(_ refs: [DatabaseTreeTableRef]) -> [ObjectCopySelection] {
        refs.compactMap { ref in
            guard let kind = kind(for: ref.table.type) else { return nil }
            return ObjectCopySelection(kind: kind, name: ref.table.name, schema: ref.qualifyingSchema)
        }
    }

    private static func kind(for type: TableInfo.TableType) -> CompareObjectKind? {
        switch type {
        case .table, .partitionedTable: return .table
        case .view: return .view
        case .materializedView: return .materializedView
        case .foreignTable, .systemTable, .externalTable, .sequence: return nil
        }
    }

    private struct Scope: Hashable {
        let database: CatalogName
        let schema: CatalogName?

        static func isBefore(_ lhs: Scope, _ rhs: Scope) -> Bool {
            (lhs.database.text, lhs.schema?.text ?? "") < (rhs.database.text, rhs.schema?.text ?? "")
        }
    }
}
