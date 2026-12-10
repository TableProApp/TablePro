import Foundation
import TableProPluginKit
import Testing

struct RedshiftTableCatalogTests {
    @Test("any listed type naming a view is a view, everything else a table")
    func listingTypes() {
        let rows: [[String?]] = [["orders", "BASE TABLE"], ["recent", "VIEW"], ["catalog", "SYSTEM VIEW"], ["bare", nil]]

        let tables = rows.compactMap { RedshiftTableCatalog.table(fromListingRow: $0) }

        #expect(tables.map(\.name) == ["orders", "recent", "catalog", "bare"])
        #expect(tables.map(\.type) == ["TABLE", "VIEW", "VIEW", "TABLE"])
        #expect(RedshiftTableCatalog.table(fromListingRow: [nil, "VIEW"]) == nil)
    }

    @Test("a schema set is listed in one query that names each schema and projects it")
    func schemaSetListing() {
        let statement = RedshiftTableCatalog.listingQuery(inSchemas: ["public", "sales"])
        #expect(statement.contains("WHERE t.table_schema IN ('public', 'sales')"))
        #expect(statement.contains("SELECT t.table_name, t.table_type, d.description AS table_comment, t.table_schema"))
        #expect(statement.contains("ORDER BY t.table_schema, t.table_name"))
        #expect(RedshiftTableCatalog.table(fromListingRow: ["orders", "BASE TABLE", nil, "sales"])?.schema == "sales")
        #expect(RedshiftTableCatalog.table(fromListingRow: ["orders", "BASE TABLE", nil])?.schema == nil)
    }

    @Test("both listings read the relation's comment from pg_description without regclass", arguments: [
        RedshiftTableCatalog.listingQuery(schema: "public"),
        RedshiftTableCatalog.listingQuery(inSchemas: ["public"]),
    ])
    func listingReadsTheRelationComment(statement: String) {
        #expect(statement.contains("d.description AS table_comment"))
        #expect(statement.contains("LEFT JOIN pg_catalog.pg_namespace n ON n.nspname = t.table_schema"))
        #expect(statement.contains("LEFT JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname = t.table_name"))
        #expect(statement.contains(
            "LEFT JOIN pg_catalog.pg_description d ON d.objoid = c.oid AND d.classoid = 1259 AND d.objsubid = 0"
        ))
        #expect(!statement.contains("regclass"))
        #expect(!statement.contains("obj_description"))
    }

    @Test("a single-schema listing projects no schema and keeps its order")
    func singleSchemaListing() {
        let statement = RedshiftTableCatalog.listingQuery(schema: "o'brien")
        #expect(statement.hasPrefix("SELECT t.table_name, t.table_type, d.description AS table_comment\n"))
        #expect(statement.contains("WHERE t.table_schema = 'o''brien'"))
        #expect(statement.hasSuffix("ORDER BY t.table_name"))
    }

    @Test("a listing row carries the relation's comment, and an empty one reads as none")
    func listingRowComment() {
        #expect(RedshiftTableCatalog.table(fromListingRow: ["orders", "BASE TABLE", "Paid orders"])?.comment == "Paid orders")
        #expect(RedshiftTableCatalog.table(fromListingRow: ["orders", "BASE TABLE", "Paid orders", "sales"])?.comment == "Paid orders")
        #expect(RedshiftTableCatalog.table(fromListingRow: ["orders", "BASE TABLE", ""])?.comment == nil)
        #expect(RedshiftTableCatalog.table(fromListingRow: ["orders", "BASE TABLE"])?.comment == nil)
    }

    @Test("a distribution key and the sort key columns in sort order")
    func distributionAndSortKeys() {
        let rows: [[String?]] = [
            ["id", "integer", "true", "1"],
            ["created_at", "timestamp", "false", "2"],
            ["region", "varchar(16)", "f", "-1"],
            ["ignored", "integer", "f", "not a number"]
        ]

        let keys = RedshiftTableCatalog.keys(fromRows: rows)

        #expect(keys.map(\.name) == ["DISTKEY", "SORTKEY"])
        #expect(keys.map(\.type) == ["DISTKEY", "SORTKEY"])
        #expect(keys.first?.columns == ["id"])
        #expect(keys.last?.columns == ["id", "created_at", "region"])
    }

    @Test("a table with neither key has no rows to report")
    func noKeys() {
        #expect(RedshiftTableCatalog.keys(fromRows: []).isEmpty)
    }
}
