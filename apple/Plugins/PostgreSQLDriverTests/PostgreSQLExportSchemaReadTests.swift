import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import Testing

struct PostgreSQLExportSchemaReadTests {
    private static let modern = PostgreSQLCapabilities(serverVersion: 170_011)
    private static let legacy = PostgreSQLCapabilities(serverVersion: 90_600)

    private static func catalog(
        _ recorder: CatalogReadRecorder,
        capabilities: PostgreSQLCapabilities = modern
    ) -> PostgreSQLCatalogExport {
        PostgreSQLCatalogExport(
            read: recorder.postgreSQLRead,
            currentSchema: "app",
            capabilities: capabilities,
            catalogCapabilities: capabilities,
            catalogPresence: nil
        )
    }

    // A per-table answer as the schema-wide statement returns it, the relation projected last.
    private static func tagged(_ rows: [[String?]], _ relation: String) -> [[PluginCellValue]] {
        rows.map { ($0 + [relation]).cells }
    }

    @Test("The schema-wide index, comment and enum reads are the per-table statements without the relname test")
    func schemaStatementsDropOnlyTheRelationTest() {
        let index = PostgreSQLIndexQueries.schemaStandaloneIndexQuery(schema: "app")
            .replacingOccurrences(of: ",\n    t.relname AS table_name", with: "")
            .replacingOccurrences(of: "ORDER BY t.relname, i.relname", with: "ORDER BY i.relname")
        #expect(index == PostgreSQLIndexQueries.standaloneIndexQuery(schema: "app", table: "orders")
            .replacingOccurrences(of: "\n  AND t.relname = 'orders'", with: ""))

        let comments = PostgreSQLCommentStatements.schemaCatalogQuery(schema: "app")
            .replacingOccurrences(of: ",\n        c.relname AS relname", with: "")
            .replacingOccurrences(of: "description, relname", with: "description")
            .replacingOccurrences(of: "ORDER BY relname, ordinal", with: "ORDER BY ordinal")
        #expect(comments == PostgreSQLCommentStatements.catalogQuery(name: "orders", schema: "app")
            .replacingOccurrences(of: "\n      AND c.relname = 'orders'", with: ""))

        let types = PostgreSQLSchemaQueries.schemaDependentEnumTypes(schema: "app")
            .replacingOccurrences(of: ",\n       used.relname", with: "")
            .replacingOccurrences(of: "DISTINCT c.relname, a.atttypid", with: "DISTINCT a.atttypid")
            .replacingOccurrences(of: "BY used.relname, t.typname", with: "BY t.typname")
        #expect(types == PostgreSQLSchemaQueries.dependentEnumTypes(schema: "app", table: "orders")
            .replacingOccurrences(of: "c.relname = 'orders'\n      AND ", with: ""))
    }

    @Test("The export's sequence read takes each default's sequence from any schema, and each table's own identity")
    func exportReadersTakeDefaultsAndIdentities() {
        let sql = PostgreSQLSequenceQueries.exportReaders(schema: "app", table: nil)
        #expect(sql.contains("d.classid = 'pg_catalog.pg_attrdef'::pg_catalog.regclass"))
        #expect(sql.contains("AND d.deptype = 'i'"))
        #expect(sql.components(separatedBy: "tn.nspname = 'app'").count - 1 == 2)
        #expect(!sql.contains("sn.nspname ="))
        #expect(!sql.contains("t.relname = '"))
        #expect(sql.contains("pg_catalog.array_agg(r.column_name ORDER BY r.column_name)::text"))
        let one = PostgreSQLSequenceQueries.exportReaders(schema: "app", table: "o'rders")
        #expect(one.components(separatedBy: "AND t.relname = 'o''rders'").count - 1 == 2)
    }

    @Test("The schema-wide index DDL gives each table what its own read gives")
    func indexDDLMatchesTheTableRead() async throws {
        let orders: [[String?]] = [
            ["orders_day", "CREATE INDEX orders_day ON app.orders USING btree (day)", "t"],
            ["orders_bad", "CREATE INDEX orders_bad ON app.orders USING btree (x)", "f"]
        ]
        let events: [[String?]] = [["events_at", "CREATE INDEX events_at ON ONLY app.events USING btree (at)", "t"]]
        let schemaRead = PostgreSQLIndexQueries.schemaStandaloneIndexQuery(schema: "app")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case schemaRead: Self.tagged(orders, "orders") + Self.tagged(events, "events")
            case PostgreSQLIndexQueries.standaloneIndexQuery(schema: "app", table: "orders"): orders.map(\.cells)
            case PostgreSQLIndexQueries.standaloneIndexQuery(schema: "app", table: "events"): events.map(\.cells)
            default: []
            }
        }
        let catalog = Self.catalog(recorder)

        let grouped = try await catalog.fetchAllIndexDDL(schema: nil)
        let ordersAlone = try await catalog.fetchIndexDDL(table: "orders", schema: nil)
        let eventsAlone = try await catalog.fetchIndexDDL(table: "events", schema: nil)

        #expect(recorder.statements.first == schemaRead)
        #expect(grouped.count == 2)
        #expect(grouped["orders"] == ordersAlone)
        #expect(grouped["events"] == eventsAlone)
        #expect(grouped["events"] == ["CREATE INDEX events_at ON app.events USING btree (at)"])
    }

    @Test("The schema-wide comment DDL names each relation the way its own read does")
    func commentDDLMatchesTheRelationRead() async throws {
        let orders: [[String?]] = [["r", nil, "People who buy"], ["r", "email", "Login, it's unique"]]
        let view: [[String?]] = [["v", nil, "Still moving"], ["v", "id", "view col"]]
        let schemaRead = PostgreSQLCommentStatements.schemaCatalogQuery(schema: "app")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case schemaRead: Self.tagged(orders, "orders") + Self.tagged(view, "Open Orders")
            case PostgreSQLCommentStatements.catalogQuery(name: "orders", schema: "app"): orders.map(\.cells)
            case PostgreSQLCommentStatements.catalogQuery(name: "Open Orders", schema: "app"): view.map(\.cells)
            default: []
            }
        }
        let catalog = Self.catalog(recorder)

        let grouped = try await catalog.fetchAllCommentDDL(schema: nil)
        let ordersAlone = try await catalog.fetchCommentDDL(table: "orders", schema: nil)
        let viewAlone = try await catalog.fetchCommentDDL(table: "Open Orders", schema: nil)

        #expect(grouped["orders"] == ordersAlone)
        #expect(grouped["Open Orders"] == viewAlone)
        #expect(viewAlone == [
            #"COMMENT ON VIEW "app"."Open Orders" IS 'Still moving'"#,
            #"COMMENT ON COLUMN "app"."Open Orders"."id" IS 'view col'"#
        ])
    }

    @Test("The schema-wide enum read gives each table its own types and labels")
    func enumTypesMatchTheTableRead() async throws {
        let orders: [[String?]] = [["mood", "{happy,sad}", "shared"], ["status", "{new,\"it's done\"}", "app"]]
        let events: [[String?]] = [["mood", "{happy,sad}", "shared"]]
        let schemaRead = PostgreSQLSchemaQueries.schemaDependentEnumTypes(schema: "app")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case schemaRead: Self.tagged(orders, "orders") + Self.tagged(events, "events")
            case PostgreSQLSchemaQueries.dependentEnumTypes(schema: "app", table: "orders"): orders.map(\.cells)
            default: []
            }
        }
        let catalog = Self.catalog(recorder)

        let grouped = try await catalog.fetchAllDependentTypes(schema: nil)
        let ordersAlone = try await catalog.fetchDependentTypesForExport(table: "orders", schema: nil)

        #expect(grouped["orders"]?.map { $0.name } == ordersAlone.map { $0.name })
        #expect(grouped["orders"]?.map { $0.labels } == ordersAlone.map { $0.labels })
        #expect(grouped["orders"]?.map { $0.schema } == ["shared", "app"])
        #expect(ordersAlone.map { $0.schema } == ["shared", "app"])
        #expect(grouped["orders"]?.last?.labels == ["new", "it's done"])
        #expect(grouped["events"]?.map { $0.name } == ["mood"])
    }

    @Test("A sequence two tables read is listed the same for both, each in its own schema, as each table's own read lists it")
    func sharedSequenceMatchesTheTableRead() async throws {
        let shared: [String?] = ["shared", "100", "1", "9223372036854775807", "5", "f", "140", "f", "bigint", "1", nil, nil, nil]
        let own: [String?] = ["orders_id_seq", "1", "1", "2147483647", "1", "f", "7", "f", "integer", "1", "orders", "id", "a"]
        let audit: [String?] = ["counter", "500", "1", "9223372036854775807", "1", "f", nil, "t", "bigint", "1", nil, nil, nil]
        let ordersReaders: [[String?]] = [
            ["app", "orders_id_seq", "{id}"], ["app", "shared", "{ref}"], ["audit", "counter", "{seen}"]
        ]
        let schemaReaders = PostgreSQLSequenceQueries.exportReaders(schema: "app", table: nil)
        let ordersRead = PostgreSQLSequenceQueries.exportReaders(schema: "app", table: "orders")
        let appListing = PostgreSQLSequenceQueries.sequenceList(
            schema: "app", dependentOnTable: nil, source: .sequencesView, namedAnyOf: ["orders_id_seq", "shared"]
        )
        let auditListing = PostgreSQLSequenceQueries.sequenceList(
            schema: "audit", dependentOnTable: nil, source: .sequencesView, namedAnyOf: ["counter"]
        )
        let auditPosition = PostgreSQLSequencePosition.query(schema: "audit", sequence: "counter")
        let copyRead = PostgreSQLSequenceQueries.sequenceList(schema: "app", dependentOnTable: "orders", source: .sequencesView)
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case schemaReaders: Self.tagged(ordersReaders, "orders") + Self.tagged([["app", "shared", "{code}"]], "customers")
            case ordersRead: Self.tagged(ordersReaders, "orders")
            case appListing: [own.cells, shared.cells]
            case auditListing: [audit.cells]
            case auditPosition: [["500", "f"].cells]
            case copyRead: [own.cells, shared.cells]
            default: []
            }
        }
        let catalog = Self.catalog(recorder)

        let grouped = try await catalog.fetchAllDependentSequences(schema: nil)
        let ordersAlone = try await catalog.fetchDependentSequencesForExport(table: "orders", schema: nil)
        let copied = try await catalog.fetchDependentSequences(table: "orders", schema: nil)

        #expect(catalog.schemaDDLReads.contains(.dependentSequences))
        #expect(grouped["orders"]?.map(\.ddl) == ordersAlone.map(\.ddl))
        #expect(grouped["orders"]?.map(\.position) == ordersAlone.map(\.position))
        #expect(ordersAlone.map(\.name) == ["orders_id_seq", "shared", "counter"])
        #expect(ordersAlone.map(\.schema) == ["app", "app", "audit"])
        #expect(ordersAlone.map(\.readingColumns) == [["id"], ["ref"], ["seen"]])
        #expect(ordersAlone.map(\.isIdentity) == [false, false, false])
        #expect(ordersAlone[2].ddl.hasPrefix("CREATE SEQUENCE \"audit\".\"counter\" "))
        #expect(ordersAlone[2].position == PluginSequencePosition(lastValue: 500, isCalled: false))
        let customers = try #require(grouped["customers"]?.first)
        #expect(customers.ddl == ordersAlone[1].ddl)
        #expect(customers.ddl.hasPrefix("CREATE SEQUENCE \"app\".\"shared\" "))
        #expect(!customers.ddl.contains("setval"))
        #expect(customers.position == PluginSequencePosition(lastValue: 140, isCalled: true))
        #expect(customers.readingColumns == ["code"])
        // Object Copy creates it in the target's schema, so its read names none.
        #expect(copied.last?.ddl.hasPrefix("CREATE SEQUENCE \"shared\" ") == true)
        #expect(copied.last?.ddl.contains("setval('\"shared\"', 140, true)") == true)
    }

    // Each last value is a statement of its own there, so a schema-wide read would make one per sequence in the schema.
    @Test("Before pg_sequences the sequences are left to each table's own read")
    func legacySequencesStayPerTable() async {
        let recorder = CatalogReadRecorder()
        let catalog = Self.catalog(recorder, capabilities: Self.legacy)

        #expect(!catalog.schemaDDLReads.contains(.dependentSequences))
        #expect(catalog.schemaDDLReads.contains(.indexDDL))
        await #expect(throws: PostgreSQLCatalogReadError.self) {
            try await catalog.fetchAllDependentSequences(schema: nil)
        }
        #expect(recorder.reads.isEmpty)
    }

    @Test("A schema-wide read at the row ceiling throws rather than answer for a table it may have cut short")
    func readAtTheCeilingThrows() throws {
        let rows = Self.tagged([["a"], ["b"]], "orders")
        #expect(throws: PostgreSQLCatalogReadError.self) {
            try PostgreSQLCatalogExport.rowsByRelation(rows, ceiling: 2)
        }
        let grouped = try PostgreSQLCatalogExport.rowsByRelation(rows + Self.tagged([["c"]], "lines"), ceiling: 4)
        #expect(grouped["orders"]?.count == 2)
        #expect(grouped["lines"]?.count == 1)
    }

    // Measured on 17.11: a table named café in NFC and a view named café in NFD sit side by side in one schema.
    @Test("Two relations whose names differ only in Unicode form make the schema-wide read throw rather than merge")
    func unicodeFormsOfOneNameThrow() {
        let composed = "caf\u{E9}"
        let decomposed = "cafe\u{301}"
        #expect(composed == decomposed)
        let rows = Self.tagged([["a"]], composed) + Self.tagged([["b"]], decomposed)
        #expect(throws: PluginCatalogNameCollision.self) {
            try PostgreSQLCatalogExport.rowsByRelation(rows)
        }
    }

    private static let composed = "caf\u{E9}"
    private static let decomposed = "cafe\u{301}"

    private static func columnStatements(_ capabilities: PostgreSQLCapabilities = modern) -> (columns: String, spellings: String) {
        (
            PostgreSQLSchemaQueries.columnsQuery(
                schema: "app", table: nil, capabilities: capabilities, includeMaterializedViews: true
            ),
            PostgreSQLSchemaQueries.columnSpellingQuery(schema: "app", table: nil, capabilities: capabilities)
        )
    }

    @Test("The schema-wide column read throws on two relations named alike in different Unicode forms")
    func exportColumnReadThrowsOnUnicodeForms() async throws {
        let statements = Self.columnStatements()
        let recorder = CatalogReadRecorder { statement in
            guard statement == statements.columns else { return [] }
            return [[Self.composed, "a", "integer", "YES", nil], [Self.decomposed, "b", "text", "YES", nil]].map(\.cells)
        }
        let catalog = Self.catalog(recorder)

        await #expect(throws: PluginCatalogNameCollision.self) {
            try await catalog.fetchAllColumnsForExport(schema: nil)
        }
        await #expect(throws: PluginCatalogNameCollision.self) {
            try await catalog.fetchAllColumns(schema: nil)
        }
    }

    // The column read goes through information_schema, which leaves out a relation the role has no privilege on.
    @Test("A relation named alike in another Unicode form only in the spelling read still throws")
    func exportColumnReadThrowsOnASpellingOnlyTwin() async throws {
        let statements = Self.columnStatements()
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case statements.columns: [[Self.composed, "a", "integer", "YES", nil]].map(\.cells)
            case statements.spellings: [[Self.decomposed, "b", nil, nil, "text"]].map(\.cells)
            default: []
            }
        }

        await #expect(throws: PluginCatalogNameCollision.self) {
            try await Self.catalog(recorder).fetchAllColumns(schema: nil)
        }
    }

    @Test("The export's column read answers as the shared read does when every name has one spelling")
    func exportColumnReadMatchesTheSharedRead() async throws {
        let statements = Self.columnStatements()
        let recorder = CatalogReadRecorder { statement in
            guard statement == statements.columns else { return [] }
            return [[Self.composed, "a", "integer", "YES", nil], ["orders", "id", "bigint", "NO", nil]].map(\.cells)
        }
        let catalog = Self.catalog(recorder)

        let exported = try await catalog.fetchAllColumnsForExport(schema: nil)
        let shared = try await catalog.fetchAllColumns(schema: nil)

        #expect(exported.keys.sorted() == shared.keys.sorted())
        #expect(exported[Self.composed]?.map { $0.name } == ["a"])
        #expect(exported["orders"]?.map { $0.name } == ["id"])
    }

    @Test("The schema-wide foreign key read throws on two tables named alike in different Unicode forms")
    func exportForeignKeyReadThrowsOnUnicodeForms() async throws {
        let statement = PostgreSQLForeignKeyQueries.foreignKeyList(schema: "app", table: nil, capabilities: Self.modern)
        let recorder = CatalogReadRecorder { asked in
            guard asked == statement else { return [] }
            return [
                [Self.composed, "a_fk", "a", "parent", "id", "app", "NO ACTION", "NO ACTION"],
                [Self.decomposed, "b_fk", "b", "parent", "id", "app", "NO ACTION", "NO ACTION"]
            ].map(\.cells)
        }
        let catalog = Self.catalog(recorder)

        await #expect(throws: PluginCatalogNameCollision.self) {
            try await catalog.fetchAllForeignKeysForExport(schema: nil)
        }
        await #expect(throws: PluginCatalogNameCollision.self) {
            try await catalog.fetchAllForeignKeys(schema: nil)
        }
    }

    @Test("The export's index read throws on two tables named alike in different Unicode forms, in either read")
    func exportIndexReadThrowsOnUnicodeForms() throws {
        let index: (String, String) -> [PluginCellValue] = { table, name in
            [table, name, "{id}", "f", "f", "btree", nil, nil, nil, "t"].cells
        }
        let twins = [index(Self.composed, "a_idx"), index(Self.decomposed, "b_idx")]
        let spellingTwin = [[Self.decomposed, "b_idx", "USING btree (id)", nil].cells]

        #expect(throws: PluginCatalogNameCollision.self) {
            try PostgreSQLPluginDriver.indexesByTable(rows: twins, spellingRows: [], keepsSpellingsApart: true)
        }
        #expect(throws: PluginCatalogNameCollision.self) {
            try PostgreSQLPluginDriver.indexesByTable(
                rows: [index(Self.composed, "a_idx")], spellingRows: spellingTwin, keepsSpellingsApart: true
            )
        }
        let shared = try PostgreSQLPluginDriver.indexesByTable(rows: twins, spellingRows: [], keepsSpellingsApart: false)
        #expect(shared.values.flatMap { $0 }.count == 2)
        let distinct = try PostgreSQLPluginDriver.indexesByTable(
            rows: [index(Self.composed, "a_idx"), index("orders", "orders_idx")], spellingRows: [], keepsSpellingsApart: true
        )
        #expect(distinct["orders"]?.map { $0.name } == ["orders_idx"])
    }
}
