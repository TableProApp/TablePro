//
//  ForeignKeyDefinition.swift
//  TablePro
//
//  Represents a foreign key definition for schema editing.
//

import Foundation
import TableProPluginKit

/// Foreign key definition for schema modification (editable structure tab)
struct EditableForeignKeyDefinition: Hashable, Codable, Identifiable {
    var id: UUID
    var name: String
    var columns: [String]
    var referencedTable: String
    var referencedColumns: [String]
    var referencedSchema: String?
    var onDelete: ReferentialAction
    var onUpdate: ReferentialAction

    enum ReferentialAction: String, Codable, CaseIterable {
        case noAction = "NO ACTION"
        case restrict = "RESTRICT"
        case cascade = "CASCADE"
        case setNull = "SET NULL"
        case setDefault = "SET DEFAULT"

        // The menus say the action in words; the SQL clause shows under the pop-up.
        var title: String {
            switch self {
            case .noAction: String(localized: "No Action")
            case .restrict: String(localized: "Restrict")
            case .cascade: String(localized: "Cascade")
            case .setNull: String(localized: "Set Null")
            case .setDefault: String(localized: "Set Default")
            }
        }
    }

    /// Create a placeholder foreign key for adding new FKs
    static func placeholder() -> EditableForeignKeyDefinition {
        EditableForeignKeyDefinition(
            id: UUID(),
            name: "",
            columns: [],
            referencedTable: "",
            referencedColumns: [],
            referencedSchema: nil,
            onDelete: .noAction,
            onUpdate: .noAction
        )
    }

    /// Whether this describes a constraint rather than a placeholder row.
    ///
    /// The name is deliberately not part of it. `CONSTRAINT name` is optional in every dialect
    /// TablePro speaks, and requiring it here is the same rule that deleted the user's foreign keys
    /// on the way to `CREATE TABLE`.
    var isValid: Bool {
        !columns.isEmpty &&
            !referencedTable.trimmingCharacters(in: .whitespaces).isEmpty &&
            !referencedColumns.isEmpty
    }

    /// Create from existing ForeignKeyInfo
    static func from(_ fkInfo: ForeignKeyInfo) -> EditableForeignKeyDefinition {
        EditableForeignKeyDefinition(
            id: fkInfo.id,
            name: fkInfo.name,
            columns: [fkInfo.column],
            referencedTable: fkInfo.referencedTable,
            referencedColumns: [fkInfo.referencedColumn],
            referencedSchema: fkInfo.referencedSchema,
            onDelete: ReferentialAction(rawValue: fkInfo.onDelete.uppercased()) ?? .noAction,
            onUpdate: ReferentialAction(rawValue: fkInfo.onUpdate.uppercased()) ?? .noAction
        )
    }

    /// One definition per constraint from rows that drivers report one per column, in the order each
    /// constraint's first row arrives. Columns keep row order, which is key order; everything else
    /// comes from the constraint's first row.
    static func grouping(_ rows: [ForeignKeyInfo]) -> [EditableForeignKeyDefinition] {
        var names: [String] = []
        var rowsByName: [String: [ForeignKeyInfo]] = [:]
        for row in rows {
            if rowsByName[row.name] == nil { names.append(row.name) }
            rowsByName[row.name, default: []].append(row)
        }
        return names.compactMap { name in
            guard let constraintRows = rowsByName[name], let first = constraintRows.first else { return nil }
            var definition = from(first)
            definition.columns = constraintRows.map(\.column)
            definition.referencedColumns = constraintRows.map(\.referencedColumn)
            return definition
        }
    }

    func toPlugin() -> PluginForeignKeyDefinition {
        PluginForeignKeyDefinition(
            name: name, columns: columns, referencedTable: referencedTable,
            referencedColumns: referencedColumns, onDelete: onDelete.rawValue, onUpdate: onUpdate.rawValue,
            referencedSchema: referencedSchema
        )
    }

    /// Convert back to ForeignKeyInfo (single column only)
    func toForeignKeyInfo() -> ForeignKeyInfo? {
        guard let column = columns.first,
              let referencedColumn = referencedColumns.first else {
            return nil
        }

        return ForeignKeyInfo(
            name: name,
            column: column,
            referencedTable: referencedTable,
            referencedColumn: referencedColumn,
            referencedSchema: referencedSchema,
            onDelete: onDelete.rawValue,
            onUpdate: onUpdate.rawValue
        )
    }

    func withNewIdentity() -> EditableForeignKeyDefinition {
        var copy = self
        copy.id = UUID()
        return copy
    }
}
