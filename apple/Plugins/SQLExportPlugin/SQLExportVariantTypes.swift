//
//  SQLExportVariantTypes.swift
//  SQLExportPlugin
//

import Foundation
import TableProMSSQLCore
import TableProPluginKit

// A SQL Server sql_variant value reads as text alone, and text alone restores as nvarchar. So the export reads each
// value's base type beside its column, one added select-list item per sql_variant column it writes.
nonisolated internal struct SQLExportVariantTypes {
    internal static let none = SQLExportVariantTypes(columns: [], databaseTypeId: "", quoteIdentifier: { $0 })

    // By the column's exact name, since a binary collation keeps two spellings of one name apart.
    private let aliases: [[UInt8]: String]
    internal let selectItems: [String]

    // `columns` are the ones the dump writes. Every other engine asks for nothing.
    internal init(columns: [PluginColumnInfo], databaseTypeId: String, quoteIdentifier: (String) -> String) {
        var aliases: [[UInt8]: String] = [:]
        var items: [String] = []
        if databaseTypeId == "SQL Server" {
            for column in columns where MSSQLVariantValue.isVariant(typeName: column.dataType) {
                let alias = "tablepro_variant_\(items.count + 1)"
                let expression = MSSQLVariantType.propertiesExpression(ofColumn: quoteIdentifier(column.name))
                aliases[PluginExportSpelling.key(column.name)] = alias
                items.append("\(expression) AS \(quoteIdentifier(alias))")
            }
        }
        self.aliases = aliases
        selectItems = items
    }

    // The position each column's base type arrived at, by the column's own. Empty when the rows do not end with every
    // item asked for, so a source that left them out is written as it was.
    internal func positions(in header: [String]) -> [Int: Int] {
        guard !aliases.isEmpty, header.count > aliases.count else { return [:] }
        let columnCount = header.count - aliases.count
        var added: [String: Int] = [:]
        for index in columnCount..<header.count { added[header[index]] = index }
        guard aliases.values.allSatisfy({ added[$0] != nil }) else { return [:] }
        var positions: [Int: Int] = [:]
        for index in 0..<columnCount {
            if let alias = aliases[PluginExportSpelling.key(header[index])] { positions[index] = added[alias] }
        }
        return positions
    }
}
