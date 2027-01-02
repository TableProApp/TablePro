//
//  CockroachRelationSQL.swift
//  PostgreSQLDriverPlugin
//
//  CockroachDB catalog statements. Pure, so they are testable without a server.
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

// Every statement names the object's own schema: reading `currentSchema` sent an export or a compare of an object
// outside the connection's schema at a same-named object in that schema. The `?? currentSchema` fallback stays at the
// call site, where the driver knows its session.
public enum CockroachRelationSQL {
    public static func tablesQuery(schema: String) -> String {
        """
        SELECT t.table_name, t.table_type, d.description AS table_comment
        FROM information_schema.tables t\(commentJoin)
        WHERE t.table_schema = \(PostgreSQLObjectQueries.quoteLiteral(schema))
        ORDER BY t.table_name
        """
    }

    public static func tablesQuery(inSchemas schemas: [String]) -> String {
        """
        SELECT t.table_name, t.table_type, d.description AS table_comment, t.table_schema
        FROM information_schema.tables t\(commentJoin)
        WHERE \(PostgreSQLObjectQueries.membership("t.table_schema", in: schemas))
        ORDER BY t.table_schema, t.table_name
        """
    }

    // pg_description also describes CockroachDB's builtin functions, under the same small oids its table ids use.
    private static let relationDescription =
        "d.objoid = c.oid AND d.classoid = 'pg_catalog.pg_class'::pg_catalog.regclass AND d.objsubid = 0"

    private static let commentJoin = """

        LEFT JOIN pg_catalog.pg_namespace n ON n.nspname = t.table_schema
        LEFT JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname = t.table_name
        LEFT JOIN pg_catalog.pg_description d
            ON \(relationDescription)
        """

    static func relationCommentQuery(name: String, schema: String) -> String {
        """
        SELECT d.description
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        JOIN pg_catalog.pg_description d ON \(relationDescription)
        WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral(name))
        """
    }

    public static func table(fromRow row: [String?]) -> PluginTableInfo? {
        guard let name = row[safe: 0] ?? nil else { return nil }
        let listedType = ((row[safe: 1] ?? nil) ?? "BASE TABLE").uppercased()
        return PluginTableInfo(
            name: name,
            type: listedType.contains("VIEW") ? "VIEW" : "TABLE",
            schema: row[safe: 3] ?? nil,
            comment: (row[safe: 2] ?? nil)?.nilIfEmpty
        )
    }

    public static func showCreateTable(table: String, schema: String) -> String {
        "SHOW CREATE TABLE \(PostgreSQLObjectQueries.qualifiedName(schema: schema, name: table))"
    }

    public static func showCreateView(view: String, schema: String) -> String {
        "SHOW CREATE VIEW \(PostgreSQLObjectQueries.qualifiedName(schema: schema, name: view))"
    }

    public static func showIndexes(table: String, schema: String) -> String {
        "SHOW INDEXES FROM \(PostgreSQLObjectQueries.qualifiedName(schema: schema, name: table))"
    }

    // `implicit` rows are the key columns CockroachDB adds itself, such as the primary key's.
    static func indexes(columns: [String], rows: [[PluginCellValue]]) -> [PluginIndexInfo] {
        struct Entry {
            let isUnique: Bool
            var keys: [String] = []
            var included: [String] = []
            var descending: [String] = []
            var expressions: [String] = []
        }
        func text(_ name: String, _ row: [PluginCellValue]) -> String? {
            columns.firstIndex(of: name).flatMap { row[safe: $0]?.asText }
        }
        func isTrue(_ name: String, _ row: [PluginCellValue]) -> Bool {
            PostgreSQLCatalogBoolean.isTrue(text(name, row))
        }

        var entries: [String: Entry] = [:]
        var order: [String] = []
        for row in rows {
            guard let name = text("index_name", row), var column = text("column_name", row),
                  !isTrue("implicit", row) else { continue }
            if entries[name] == nil {
                order.append(name)
                entries[name] = Entry(isUnique: text("non_unique", row) != nil && !isTrue("non_unique", row))
            }
            if isTrue("storing", row) {
                entries[name]?.included.append(column)
                continue
            }
            // An expression is listed under a hidden column of CockroachDB's own.
            if column.hasPrefix("crdb_internal_idx_expr"), let expression = text("definition", row) {
                column = expression
                entries[name]?.expressions.append(expression)
            }
            entries[name]?.keys.append(column)
            if text("direction", row) == "DESC" { entries[name]?.descending.append(column) }
        }

        return order.compactMap { name in
            guard let entry = entries[name] else { return nil }
            let isPrimary = name.hasSuffix("_pkey") || name.lowercased() == "primary"
            return PluginIndexInfo(
                name: name,
                columns: entry.keys,
                isUnique: entry.isUnique,
                isPrimary: isPrimary,
                type: "BTREE",
                columnPrefixes: nil,
                whereClause: nil,
                expressions: entry.expressions.isEmpty ? nil : entry.expressions,
                // The primary key stores every other column without the table saying so.
                includedColumns: isPrimary || entry.included.isEmpty ? nil : entry.included,
                ddlMethodAndKeys: nil,
                ddlWhereClause: nil,
                isValid: nil,
                descendingColumns: entry.descending.isEmpty ? nil : entry.descending,
                isConstraint: nil
            )
        }
    }

    /// The key subquery pairs a constraint with its own table: CockroachDB names constraints per
    /// table, so pairing on name and schema alone joined every table's `primary` to every other's.
    static func columnsQuery(schema: String, table: String?) -> String {
        ColumnQueryShape.informationSchemaColumnsQuery(schema: schema, table: table)
    }
}
