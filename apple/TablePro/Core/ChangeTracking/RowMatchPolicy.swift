//
//  RowMatchPolicy.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// How a table without a primary key identifies the row a save is about to write.
///
/// Such a save matches every column against the value the grid read, and the two sets here are the
/// columns that cannot take part in that plainly. They travel together because they are resolved
/// together, from one column list and one engine's metadata: carrying them separately let a path
/// plumb one and forget the other, and a forgotten text set is a save that silently writes nothing.
struct RowMatchPolicy: Equatable, Sendable {
    /// Columns left out of the match entirely, because the engine cannot compare the value at all.
    let excludedColumns: Set<String>

    /// Columns matched through the server's own text rendering rather than the value, because the
    /// text the grid read does not compare equal to what it was read from. See
    /// `PluginMetadataSnapshot.SchemaInfo.rowMatchTextTypePrefixes`.
    let textColumns: Set<String>

    // Four-byte FLOAT columns the grid read in full, matched by the double the server widens them to.
    let floatColumns: Set<String>

    static let none = RowMatchPolicy()

    init(excludedColumns: Set<String> = [], textColumns: Set<String> = [], floatColumns: Set<String> = []) {
        self.excludedColumns = excludedColumns
        self.textColumns = textColumns
        self.floatColumns = floatColumns
    }

    var isEmpty: Bool { excludedColumns.isEmpty && textColumns.isEmpty && floatColumns.isEmpty }

    // MySQL compares a FLOAT and a literal as doubles, so `3.1415927` finds no row and `3.1415927410125732` does.
    func matchedValue(_ value: PluginCellValue, for column: String) -> PluginCellValue {
        guard floatColumns.contains(column), let text = value.asText, let float = Float(text), float.isFinite else {
            return value
        }
        return .text(Double(float).description)
    }

    // Such text could match another row, and written back it replaces what the server could not convert
    // (`SchemaInfo.readsUnreadableTextAsReplacement`). The SQL Server plugin's save refuses the same.
    static func holdsUnreadableText(_ value: PluginCellValue, databaseType: DatabaseType) -> Bool {
        guard let text = value.asText, text.unicodeScalars.contains("\u{FFFD}") else { return false }
        return readsUnreadableTextAsReplacement(databaseType)
    }

    static func readsUnreadableTextAsReplacement(_ databaseType: DatabaseType) -> Bool {
        PluginMetadataRegistry.shared.snapshot(for: databaseType)?.schema.readsUnreadableTextAsReplacement ?? false
    }

    /// What a keyless row match compares against for one column, already quoted.
    ///
    /// A keyed match never reaches here: it compares the primary key, which is the one thing the engine guarantees
    /// round-trips. For a keyless match the app has only the value the grid read, and on the types the policy lists
    /// that value does not compare equal to the column, so the server is asked to convert the column first. MySQL
    /// spells that `CONCAT`. SQL Server refuses `=` on `ntext`, `text`, `image` and `xml` (Msg 402) and on
    /// `sql_variant` and spatial types, and compares each exactly once the column is cast to the type the value was
    /// bound as (measured on SQL Server 2022).
    func matchExpression(for column: String, quoted: String, value: PluginCellValue, databaseType: DatabaseType) -> String {
        guard textColumns.contains(column) else { return quoted }
        switch databaseType {
        case .mssql:
            let target = value.asBytes == nil ? "NVARCHAR(MAX)" : "VARBINARY(MAX)"
            return "CAST(\(quoted) AS \(target))"
        default:
            return "CONCAT(\(quoted))"
        }
    }
}
