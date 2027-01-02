//
//  TableDefinitionRenderer.swift
//  TablePro
//
//  Canonical text for one table's structure, rendered from parsed metadata
//  rather than from driver DDL. Both sides of a comparison render through the
//  same function, so a formatting difference can never show up as a difference.
//

import Foundation
import TableProPluginKit

internal enum TableDefinitionRenderer {
    internal static func lines(for snapshot: TableStructureSnapshot) -> [String] {
        var result: [String] = ["TABLE \(snapshot.name)"]

        for column in snapshot.columns {
            result.append("  COLUMN \(column.name) \(column.dataType)\(columnAttributes(column))")
        }

        let primaryKey = snapshot.primaryKeyColumns
        if !primaryKey.isEmpty {
            result.append("  PRIMARY KEY (\(primaryKey.joined(separator: ", ")))")
        }

        result += indexLines(for: snapshot.indexes).map { "  " + $0 }

        for foreignKey in snapshot.foreignKeys
            .sorted(by: { $0.name.localizedStandardCompare($1.name) == .orderedAscending }) {
            let columns = foreignKey.columns.joined(separator: ", ")
            let referenced = foreignKey.referencedColumns.joined(separator: ", ")
            result.append(
                "  FOREIGN KEY \(foreignKey.name) (\(columns)) REFERENCES \(foreignKey.referencedTable) (\(referenced))"
                    + " ON DELETE \(foreignKey.onDelete.rawValue) ON UPDATE \(foreignKey.onUpdate.rawValue)"
            )
        }

        if let engine = snapshot.engine, !engine.isEmpty {
            result.append("  ENGINE \(engine)")
        }
        if let collation = snapshot.collation, !collation.isEmpty {
            result.append("  COLLATE \(collation)")
        }
        return result
    }

    internal static func indexLines(for indexes: [EditableIndexDefinition]) -> [String] {
        indexes.filter { !$0.isPrimary }
            .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            .map(indexLine)
    }

    private static func indexLine(_ index: EditableIndexDefinition) -> String {
        let unique = index.isUnique ? "UNIQUE " : ""
        let nullsOrder = index.keyNullsOrder ?? []
        let keys = index.columns.enumerated().map { position, column in
            [column, index.descendingColumns.contains(column) ? "DESC" : "", nullsOrder[safe: position] ?? ""]
                .filter { !$0.isEmpty }.joined(separator: " ")
        }
        var line = "\(unique)INDEX \(index.name) (\(keys.joined(separator: ", "))) USING \(index.type.rawValue)"
        if !index.includedColumns.isEmpty {
            line += " INCLUDE (\(index.includedColumns.joined(separator: ", ")))"
        }
        if let whereClause = index.whereClause, !whereClause.isEmpty {
            line += " WHERE \(whereClause)"
        }
        if let comment = index.catalogComment { line += " COMMENT '\(comment)'" }
        // One word for both, so MariaDB's IGNORED beside MySQL's INVISIBLE reads as the same.
        if index.isHidden { line += " INVISIBLE" }
        return line
    }

    // Options Oracle and SAP HANA never read stay out, and the kind shows, so ALWAYS against BY DEFAULT reads apart.
    private static func identityAttribute(_ identity: PluginIdentityOptions?) -> String {
        guard let identity else { return "AUTO_INCREMENT" }
        let options = identity.seed.isEmpty && identity.increment.isEmpty ? "" : "(\(identity.seed),\(identity.increment))"
        return "AUTO_INCREMENT\(options)" + (identity.kind.map { " GENERATED \($0.rawValue)" } ?? "")
    }

    private static func generationAttribute(_ column: EditableColumnDefinition) -> String? {
        let expression = column.generationExpression?.nilIfEmpty
        guard column.isReadable else {
            return [GenerationKind.ephemeral.rawValue, expression].compactMap { $0 }.joined(separator: " ")
        }
        guard column.isComputed else { return nil }
        return ["GENERATED ALWAYS", expression.map { "AS (\($0))" }, column.generationKind?.rawValue]
            .compactMap { $0 }.joined(separator: " ")
    }

    private static func columnAttributes(_ column: EditableColumnDefinition) -> String {
        var parts: [String] = []
        if column.unsigned { parts.append("UNSIGNED") }
        parts.append(column.isNullable ? "NULL" : "NOT NULL")
        if let defaultValue = column.defaultValue, !defaultValue.isEmpty {
            parts.append("DEFAULT \(defaultValue)")
        }
        if let generation = generationAttribute(column) { parts.append(generation) }
        if column.autoIncrement {
            parts.append(identityAttribute(column.identity))
        }
        if let onUpdate = column.onUpdate, !onUpdate.isEmpty { parts.append("ON UPDATE \(onUpdate)") }
        if column.isInvisible { parts.append("INVISIBLE") }
        if let charset = column.charset, !charset.isEmpty { parts.append("CHARACTER SET \(charset)") }
        if let collation = column.collation, !collation.isEmpty { parts.append("COLLATE \(collation)") }
        if let comment = column.comment, !comment.isEmpty { parts.append("COMMENT '\(comment)'") }
        return parts.isEmpty ? "" : " " + parts.joined(separator: " ")
    }
}
