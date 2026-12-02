import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

nonisolated enum RedshiftTableCatalog {
    static func listingQuery(schema: String) -> String {
        """
        SELECT t.table_name, t.table_type, d.description AS table_comment
        FROM information_schema.tables t\(commentJoin)
        WHERE t.table_schema = \(PostgreSQLObjectQueries.quoteLiteral(schema))
        ORDER BY t.table_name
        """
    }

    static func listingQuery(inSchemas schemas: [String]) -> String {
        """
        SELECT t.table_name, t.table_type, d.description AS table_comment, t.table_schema
        FROM information_schema.tables t\(commentJoin)
        WHERE \(PostgreSQLObjectQueries.membership("t.table_schema", in: schemas))
        ORDER BY t.table_schema, t.table_name
        """
    }

    // 1259 is pg_class's oid, as Redshift's COMMENT page shows; Redshift lists regclass among its unsupported types.
    private static let commentJoin = """

        LEFT JOIN pg_catalog.pg_namespace n ON n.nspname = t.table_schema
        LEFT JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname = t.table_name
        LEFT JOIN pg_catalog.pg_description d ON d.objoid = c.oid AND d.classoid = 1259 AND d.objsubid = 0
        """

    static func table(fromListingRow row: [String?]) -> PluginTableInfo? {
        guard let name = row[safe: 0] ?? nil else { return nil }
        let listedType = (row[safe: 1] ?? nil) ?? "BASE TABLE"
        return PluginTableInfo(
            name: name,
            type: listedType.contains("VIEW") ? "VIEW" : "TABLE",
            schema: row[safe: 3] ?? nil,
            comment: (row[safe: 2] ?? nil)?.nilIfEmpty
        )
    }

    static func keysQuery(schema: String, table: String) -> String {
        """
        SELECT
            "column",
            type,
            distkey,
            sortkey
        FROM pg_table_def
        WHERE schemaname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND tablename = \(PostgreSQLObjectQueries.quoteLiteral(table))
          AND (distkey = true OR sortkey != 0)
        ORDER BY sortkey
        """
    }

    static func keys(fromRows rows: [[String?]]) -> [PluginIndexInfo] {
        var distkeyColumns: [String] = []
        var sortkeyColumns: [String] = []
        for row in rows {
            guard let column = row[safe: 0] ?? nil else { continue }
            if PostgreSQLCatalogBoolean.isTrue(row[safe: 2] ?? nil) {
                distkeyColumns.append(column)
            }
            let sortKeyPosition = (row[safe: 3] ?? nil).flatMap { Int($0) } ?? 0
            if sortKeyPosition != 0 {
                sortkeyColumns.append(column)
            }
        }

        var keys: [PluginIndexInfo] = []
        if !distkeyColumns.isEmpty {
            keys.append(PluginIndexInfo(name: "DISTKEY", columns: distkeyColumns, type: "DISTKEY"))
        }
        if !sortkeyColumns.isEmpty {
            keys.append(PluginIndexInfo(name: "SORTKEY", columns: sortkeyColumns, type: "SORTKEY"))
        }
        return keys
    }
}
