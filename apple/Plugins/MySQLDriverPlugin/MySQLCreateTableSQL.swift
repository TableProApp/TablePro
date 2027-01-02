//
//  MySQLCreateTableSQL.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProMySQLCore
import TableProPluginKit

/// MySQL's `CREATE TABLE` text, with no driver behind it.
///
/// `isMariaDB` is threaded rather than defaulted. MariaDB and MySQL spell an expression default
/// differently, the flag is driver state that `PluginCreateTableDefinition` does not carry, and a
/// default here would silently give every MariaDB table MySQL's parentheses.
nonisolated internal func mysqlCreateTableSQL(
    definition: PluginCreateTableDefinition,
    isMariaDB: Bool,
    takesInvisible: Bool = true,
    indexOptions: MySQLIndexOptions = .commentOnly
) -> String? {
    guard !definition.columns.isEmpty else { return nil }

    // Neither server creates a table with no visible column, which is what an account that reads only the invisible
    // ones sees.
    let hasVisibleColumn = definition.columns.contains { !$0.isInvisible }
    var parts = definition.columns.map {
        mysqlColumnDefinitionSQL(
            $0.keepingInvisible(takesInvisible && hasVisibleColumn, onMariaDB: isMariaDB), isMariaDB: isMariaDB
        )
    }

    var keyColumns = definition.primaryKeyColumns
    if keyColumns.isEmpty {
        keyColumns = definition.columns.filter(\.autoIncrement).map(\.name)
    }
    if !keyColumns.isEmpty {
        parts.append("PRIMARY KEY (\(keyColumns.map(mysqlQuoteIdentifier).joined(separator: ", ")))")
    }

    parts.append(contentsOf: definition.indexes.map { mysqlIndexDefinitionSQL($0, options: indexOptions) })
    parts.append(contentsOf: definition.foreignKeys.map(mysqlForeignKeyDefinitionSQL))

    let ifNotExists = definition.ifNotExists ? " IF NOT EXISTS" : ""
    var sql = "CREATE TABLE\(ifNotExists) \(mysqlQuoteIdentifier(definition.tableName)) (\n"
    sql += parts.map { "    \($0)" }.joined(separator: ",\n")
    sql += "\n)"

    var tableOptions: [String] = []
    if let engine = definition.engine, !engine.isEmpty {
        tableOptions.append("ENGINE=\(mysqlCharsetName(engine))")
    }
    if let charset = definition.charset, !charset.isEmpty {
        tableOptions.append("DEFAULT CHARSET=\(mysqlCharsetName(charset))")
    }
    if let collation = definition.collation, !collation.isEmpty {
        tableOptions.append("COLLATE=\(mysqlCharsetName(collation))")
    }
    if !tableOptions.isEmpty {
        sql += " " + tableOptions.joined(separator: " ")
    }

    return sql + ";"
}

nonisolated internal enum MySQLIndexKeyPart: Equatable {
    case column(String, prefixLength: Int?)
    case expression(String)

    var text: String {
        switch self {
        case .column(let name, _): return name
        case .expression(let expression): return expression
        }
    }

    var sql: String {
        switch self {
        case .column(let name, let prefixLength?): return "\(mysqlQuoteIdentifier(name))(\(prefixLength))"
        case .column(let name, nil): return mysqlQuoteIdentifier(name)
        case .expression(let expression): return "(\(expression))"
        }
    }
}

nonisolated internal struct MySQLIndexKey: Equatable {
    let part: MySQLIndexKeyPart
    let isDescending: Bool

    var sql: String {
        isDescending ? "\(part.sql) DESC" : part.sql
    }
}

nonisolated internal func mysqlIndexKeyClause(_ keys: [MySQLIndexKey], type: String?) -> String {
    var clause = "(\(keys.map(\.sql).joined(separator: ", ")))"
    let upperType = type?.uppercased() ?? ""
    if upperType == "BTREE" || upperType == "HASH" {
        clause += " USING \(upperType)"
    }
    return clause
}

nonisolated internal func mysqlIndexKeys(of index: PluginIndexDefinition) -> [MySQLIndexKey] {
    let expressions = Set(index.expressions ?? [])
    // Only a b-tree takes an order, and the type can be changed in the editor.
    let takesOrder = !["HASH", "FULLTEXT", "SPATIAL"].contains(index.indexType?.uppercased() ?? "")
    let descending = takesOrder ? Set(index.descendingColumns ?? []) : []
    return index.columns.map { column in
        let part: MySQLIndexKeyPart = expressions.contains(column)
            ? .expression(column)
            : .column(column, prefixLength: index.columnPrefixes?[column])
        return MySQLIndexKey(part: part, isDescending: descending.contains(column))
    }
}

// What the server takes after an index's keys. `hiddenWord` is how it says the optimizer leaves the index out.
nonisolated internal struct MySQLIndexOptions: Equatable {
    static let commentOnly = MySQLIndexOptions(takesComment: true, hiddenWord: nil)

    let takesComment: Bool
    let hiddenWord: String?
}

nonisolated internal func mysqlIndexDefinitionSQL(
    _ index: PluginIndexDefinition,
    options: MySQLIndexOptions = .commentOnly
) -> String {
    let upperType = index.indexType?.uppercased() ?? ""
    let kind: String
    switch upperType {
    case "FULLTEXT": kind = "FULLTEXT INDEX"
    case "SPATIAL": kind = "SPATIAL INDEX"
    default: kind = index.isUnique ? "UNIQUE INDEX" : "INDEX"
    }
    let keys = mysqlReadIndexKeys(index, options: options) ?? mysqlIndexKeyClause(mysqlIndexKeys(of: index), type: upperType)
    return "\(kind) \(mysqlQuoteIdentifier(index.name)) \(keys)"
}

// Each server refuses the other's word, and a script or a copy may go from one to the other.
nonisolated private func mysqlReadIndexKeys(_ index: PluginIndexDefinition, options: MySQLIndexOptions) -> String? {
    guard options.takesComment, let spelling = index.ddlMethodAndKeys?.nilIfEmpty else { return nil }
    guard let word = mysqlHiddenWord(in: spelling) else { return spelling }
    return ([String(spelling.dropLast(word.count + 1))] + [options.hiddenWord].compactMap { $0 }).joined(separator: " ")
}

nonisolated private func mysqlHiddenWord(in spelling: String) -> String? {
    ["INVISIBLE", "IGNORED"].first { spelling.hasSuffix(" \($0)") }
}

// A server that hides an index and isn't known to take a word for it: the index added in its place would be in use. An
// edit that leaves the spelling behind is refused by the structure editor, which names everything in it.
nonisolated internal func mysqlHiddenIndexRefusal(
    from old: PluginIndexDefinition,
    to new: PluginIndexDefinition,
    options: MySQLIndexOptions
) -> String? {
    guard options.hiddenWord == nil, let word = old.ddlMethodAndKeys.flatMap(mysqlHiddenWord),
          new.ddlMethodAndKeys.flatMap(mysqlHiddenWord) != nil else { return nil }
    return String(
        format: String(localized: "Index %1$@ uses %2$@. Changing it here would lose that, so change it in SQL instead."),
        old.name, word
    )
}

// `spelling` is the session's: a key part is the catalog's backslash-escaped text.
nonisolated internal func mysqlAddIndexSQL(
    table: String,
    index: PluginIndexDefinition,
    spelling: MySQLLiteralSpelling,
    options: MySQLIndexOptions = .commentOnly
) -> String {
    spelling.respelled("ALTER TABLE \(mysqlQuoteIdentifier(table)) ADD \(mysqlIndexDefinitionSQL(index, options: options))")
}

nonisolated internal func mysqlModifyIndexSQL(
    table: String,
    oldIndexName: String,
    newIndex: PluginIndexDefinition,
    flavor: MySQLServerFlavor,
    spelling: MySQLLiteralSpelling,
    options: MySQLIndexOptions = .commentOnly
) -> String? {
    guard flavor == .mysql || flavor == .mariadb else { return nil }
    return spelling.respelled(
        "ALTER TABLE \(mysqlQuoteIdentifier(table)) DROP INDEX \(mysqlQuoteIdentifier(oldIndexName)), "
            + "ADD \(mysqlIndexDefinitionSQL(newIndex, options: options))"
    )
}

/// `PRIMARY`, in any case, names the primary key and nothing else: MariaDB 13 refuses
/// `ADD INDEX primary (b)` with ERROR 1280. Refused before the save, because a save that splits a
/// replacement of the key's row drops the key first and then cannot add anything back.
nonisolated internal func mysqlReservedIndexNameRefusal(for index: PluginIndexDefinition) -> String? {
    guard index.name.caseInsensitiveCompare("PRIMARY") == .orderedSame else { return nil }
    return String(
        localized: "PRIMARY is the primary key's name, and no other index can take it. Rename the index, or change the key on the Columns tab."
    )
}

// A key part, and the key list read from the catalog, go into the statement as SQL.
nonisolated internal func mysqlIndexExpressionRefusal(for index: PluginIndexDefinition, flavor: MySQLServerFlavor) -> String? {
    let texts = (index.expressions ?? []) + [index.ddlMethodAndKeys].compactMap { $0 }
    guard !texts.allSatisfy({ $0.isEmpty || mysqlIsSingleExpression($0, flavor: flavor) }) else { return nil }
    return String(format: String(localized: "Index %@ has a key part that is not one SQL expression."), index.name)
}

/// `CONSTRAINT name` is optional in MySQL's grammar and the server invents one when it is left out,
/// so a blank name writes no clause rather than `CONSTRAINT `` `` ``, which is a syntax error.
nonisolated internal func mysqlForeignKeyDefinitionSQL(_ foreignKey: PluginForeignKeyDefinition) -> String {
    let columns = foreignKey.columns.map(mysqlQuoteIdentifier).joined(separator: ", ")
    let referencedColumns = foreignKey.referencedColumns.map(mysqlQuoteIdentifier).joined(separator: ", ")
    let referencedTable: String
    if let schema = foreignKey.referencedSchema, !schema.isEmpty {
        referencedTable = "\(mysqlQuoteIdentifier(schema)).\(mysqlQuoteIdentifier(foreignKey.referencedTable))"
    } else {
        referencedTable = mysqlQuoteIdentifier(foreignKey.referencedTable)
    }

    let constraint = foreignKey.name.isEmpty
        ? ""
        : "CONSTRAINT \(mysqlQuoteIdentifier(foreignKey.name)) "
    var definition = "\(constraint)FOREIGN KEY (\(columns)) REFERENCES \(referencedTable)"
    if !referencedColumns.isEmpty {
        definition += " (\(referencedColumns))"
    }

    let onDelete = mysqlReferentialAction(foreignKey.onDelete)
    if onDelete != "NO ACTION" {
        definition += " ON DELETE \(onDelete)"
    }

    let onUpdate = mysqlReferentialAction(foreignKey.onUpdate)
    if onUpdate != "NO ACTION" {
        definition += " ON UPDATE \(onUpdate)"
    }

    return definition
}

// Catalog text that is no referential action goes in as a name, which the server refuses.
nonisolated private func mysqlReferentialAction(_ action: String) -> String {
    let actions = ["CASCADE", "SET NULL", "SET DEFAULT", "RESTRICT", "NO ACTION"]
    return actions.first { $0 == action.uppercased() } ?? mysqlQuoteIdentifier(action)
}
