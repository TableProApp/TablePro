import Foundation
import TableProPluginKit
import Testing

// The Engine a table reports is its access method, not the product: heap, or one an extension adds. Before 12 a
// table's relam is 0, so the outer join answers NULL there instead of dropping the table.
struct PostgreSQLTableMetadataQueryTests {
    @Test("The table read takes the access method from pg_am through relam")
    func tableRead() {
        #expect(PostgreSQLSchemaQueries.tableMetadata(schema: "public", table: "orders") == Self.tableRead)
    }

    @Test("The whole-schema read takes the same access method, after the same fields")
    func schemaRead() {
        #expect(PostgreSQLSchemaQueries.allTableMetadata(schema: "public") == Self.schemaRead)
    }

    private static let tableRead = """
        SELECT
            pg_catalog.pg_total_relation_size(c.oid) AS total_size,
            pg_catalog.pg_table_size(c.oid) AS data_size,
            pg_catalog.pg_indexes_size(c.oid) AS index_size,
            c.reltuples::bigint AS row_count,
            pg_catalog.obj_description(c.oid, 'pg_class') AS comment,
            am.amname AS access_method,
            pg_catalog.pg_get_userbyid(c.relowner) AS owner
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam
        WHERE c.relname = 'orders'
          AND n.nspname = 'public'
        """

    private static let schemaRead = """
        SELECT
            c.relname AS table_name,
            pg_catalog.pg_total_relation_size(c.oid) AS total_size,
            pg_catalog.pg_table_size(c.oid) AS data_size,
            pg_catalog.pg_indexes_size(c.oid) AS index_size,
            c.reltuples::bigint AS row_count,
            pg_catalog.obj_description(c.oid, 'pg_class') AS comment,
            am.amname AS access_method
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam
        WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p', 'm', 'f')
        ORDER BY c.relname
        """
}
