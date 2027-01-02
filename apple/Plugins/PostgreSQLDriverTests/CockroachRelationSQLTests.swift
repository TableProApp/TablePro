//
//  CockroachRelationSQLTests.swift
//  TableProTests
//
//  Tests for the CockroachDB SHOW statement builders (compiled via the plugin source list).
//  Regression cover for metadata reads that took a schema argument and queried the session's
//  current schema instead, so an export or compare of an object outside the connection's own
//  schema read a same-named object in that schema or failed to find one at all.
//

import Foundation
import TableProPluginKit
import Testing

struct CockroachRelationSQLTests {
    @Test("A schema set is listed in one query that names each schema and projects it")
    func schemaSetListing() {
        let statement = CockroachRelationSQL.tablesQuery(inSchemas: ["public", "o'brien"])
        #expect(statement.contains("WHERE t.table_schema IN ('public', 'o''brien')"))
        #expect(statement.contains("SELECT t.table_name, t.table_type, d.description AS table_comment, t.table_schema"))
        #expect(statement.contains("ORDER BY t.table_schema, t.table_name"))
        #expect(CockroachRelationSQL.tablesQuery(inSchemas: []).contains("WHERE false"))
    }

    @Test("Both listings read each relation's own comment in the same query", arguments: [
        CockroachRelationSQL.tablesQuery(schema: "public"),
        CockroachRelationSQL.tablesQuery(inSchemas: ["public"]),
    ])
    func listingReadsTheRelationComment(statement: String) {
        #expect(statement.contains("d.description AS table_comment"))
        #expect(statement.contains("LEFT JOIN pg_catalog.pg_namespace n ON n.nspname = t.table_schema"))
        #expect(statement.contains("LEFT JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname = t.table_name"))
        #expect(statement.contains(
            "ON d.objoid = c.oid AND d.classoid = 'pg_catalog.pg_class'::pg_catalog.regclass AND d.objsubid = 0"
        ))
        #expect(!statement.contains("obj_description"))
    }

    @Test("A single-schema listing projects no schema and keeps its order")
    func singleSchemaListing() {
        let statement = CockroachRelationSQL.tablesQuery(schema: "o'brien")
        #expect(statement.hasPrefix("SELECT t.table_name, t.table_type, d.description AS table_comment\n"))
        #expect(statement.contains("WHERE t.table_schema = 'o''brien'"))
        #expect(statement.hasSuffix("ORDER BY t.table_name"))
    }

    @Test("Table Info reads only the relation's own comment row, never a builtin's sharing its oid")
    func relationCommentReadsOnlyThePgClassRow() {
        let query = CockroachRelationSQL.relationCommentQuery(name: "orders", schema: "analytics")
        #expect(query.contains(
            "JOIN pg_catalog.pg_description d ON d.objoid = c.oid AND d.classoid = 'pg_catalog.pg_class'::pg_catalog.regclass AND d.objsubid = 0"
        ))
        #expect(query.contains("WHERE n.nspname = 'analytics'"))
        #expect(query.contains("AND c.relname = 'orders'"))
    }

    @Test("A listing row keeps its schema when the query projects one")
    func listingRowSchema() {
        let view = CockroachRelationSQL.table(fromRow: ["daily", "VIEW", nil, "analytics"])
        #expect(view?.name == "daily")
        #expect(view?.type == "VIEW")
        #expect(view?.schema == "analytics")
        #expect(CockroachRelationSQL.table(fromRow: ["orders", "BASE TABLE", nil])?.schema == nil)
        #expect(CockroachRelationSQL.table(fromRow: [nil, "VIEW"]) == nil)
    }

    @Test("A listing row carries the relation's comment, and an empty one reads as none")
    func listingRowComment() {
        #expect(CockroachRelationSQL.table(fromRow: ["orders", "BASE TABLE", "Paid orders"])?.comment == "Paid orders")
        #expect(CockroachRelationSQL.table(fromRow: ["orders", "BASE TABLE", "Paid orders", "sales"])?.comment == "Paid orders")
        #expect(CockroachRelationSQL.table(fromRow: ["orders", "BASE TABLE", ""])?.comment == nil)
        #expect(CockroachRelationSQL.table(fromRow: ["orders", "BASE TABLE", nil])?.comment == nil)
    }

    @Test("SHOW CREATE TABLE names the requested schema")
    func showCreateTableNamesRequestedSchema() {
        let statement = CockroachRelationSQL.showCreateTable(table: "orders", schema: "analytics")
        #expect(statement == "SHOW CREATE TABLE \"analytics\".\"orders\"")
    }

    @Test("SHOW CREATE VIEW names the requested schema")
    func showCreateViewNamesRequestedSchema() {
        let statement = CockroachRelationSQL.showCreateView(view: "daily_rides", schema: "analytics")
        #expect(statement == "SHOW CREATE VIEW \"analytics\".\"daily_rides\"")
    }

    @Test("SHOW INDEXES names the requested schema")
    func showIndexesNamesRequestedSchema() {
        let statement = CockroachRelationSQL.showIndexes(table: "orders", schema: "analytics")
        #expect(statement == "SHOW INDEXES FROM \"analytics\".\"orders\"")
    }

    // The rows CockroachDB v25.2 lists for a table with no primary key of its own.
    @Test("SHOW INDEXES tells keys from stored columns, and says which are descending")
    func indexesKeepKeysAndOrder() {
        let columns = ["index_name", "non_unique", "column_name", "definition", "direction", "storing", "implicit"]
        let indexes = CockroachRelationSQL.indexes(columns: columns, rows: [
            ["desc1_pkey", "f", "rowid", "rowid", "ASC", "f", "f"],
            ["desc1_pkey", "f", "a", "a", "N/A", "t", "f"],
            ["i2", "t", "a", "a", "ASC", "f", "f"],
            ["i2", "t", "b", "b", "DESC", "f", "f"],
            ["i2", "t", "rowid", "rowid", "ASC", "f", "t"],
            ["i5", "f", "b", "b", "ASC", "f", "f"],
            ["i5", "f", "a", "a", "N/A", "t", "f"],
            ["i5", "f", "rowid", "rowid", "ASC", "t", "t"],
            ["i6", "t", "crdb_internal_idx_expr", "(lower(c))", "DESC", "f", "f"]
        ])
        #expect(indexes.map(\.name) == ["desc1_pkey", "i2", "i5", "i6"])
        #expect(indexes.map(\.columns) == [["rowid"], ["a", "b"], ["b"], ["(lower(c))"]])
        #expect(indexes.map(\.includedColumns) == [nil, nil, ["a"], nil])
        #expect(indexes.map(\.descendingColumns) == [nil, ["b"], nil, ["(lower(c))"]])
        #expect(indexes.map(\.expressions) == [nil, nil, nil, ["(lower(c))"]])
        #expect(indexes.map(\.isUnique) == [true, false, true, false])
        #expect(indexes.map(\.isPrimary) == [true, false, false, false])
    }

    @Test("no builder substitutes the public schema", arguments: ["public", "analytics", "s2", "Mixed Case"])
    func everyBuilderCarriesTheSchemaThrough(schema: String) {
        let statements = [
            CockroachRelationSQL.showCreateTable(table: "orders", schema: schema),
            CockroachRelationSQL.showCreateView(view: "orders", schema: schema),
            CockroachRelationSQL.showIndexes(table: "orders", schema: schema),
        ]
        for statement in statements {
            #expect(statement.contains("\"\(schema)\".\"orders\""))
            if schema != "public" {
                #expect(!statement.contains("\"public\"."))
            }
        }
    }

    @Test("an embedded double quote is doubled in both parts")
    func embeddedQuoteIsDoubled() {
        let statement = CockroachRelationSQL.showCreateTable(table: "we\"ird", schema: "my\"schema")
        #expect(statement == "SHOW CREATE TABLE \"my\"\"schema\".\"we\"\"ird\"")
    }

    @Test("the target is the shared qualified name")
    func targetIsSharedQualifiedName() {
        let target = PostgreSQLObjectQueries.qualifiedName(schema: "s", name: "t")
        #expect(CockroachRelationSQL.showCreateTable(table: "t", schema: "s").hasSuffix(target))
        #expect(CockroachRelationSQL.showCreateView(view: "t", schema: "s").hasSuffix(target))
        #expect(CockroachRelationSQL.showIndexes(table: "t", schema: "s").hasSuffix(target))
    }

    @Test("the column read pairs each key constraint with its own table", arguments: ["orders", nil] as [String?])
    func columnReadPairsKeysWithTheirTable(table: String?) {
        let query = CockroachRelationSQL.columnsQuery(schema: "analytics", table: table)
        #expect(query.contains("AND tc.table_name = kcu.table_name"))
        #expect(query.contains("AND tc.table_schema = 'analytics'"))
        #expect(query.contains("WHERE c.table_schema = 'analytics'"))
        #expect(query.contains("AND tc.table_name = 'orders'") == (table != nil))
        #expect(query.contains("c.table_name,\n") == (table == nil))
    }

    @Test("the name carries no database component")
    func nameCarriesNoDatabaseComponent() {
        let statements = [
            CockroachRelationSQL.showCreateTable(table: "orders", schema: "analytics"),
            CockroachRelationSQL.showCreateView(view: "orders", schema: "analytics"),
            CockroachRelationSQL.showIndexes(table: "orders", schema: "analytics"),
        ]
        for statement in statements {
            #expect(statement.components(separatedBy: ".").count == 2)
        }
    }
}
