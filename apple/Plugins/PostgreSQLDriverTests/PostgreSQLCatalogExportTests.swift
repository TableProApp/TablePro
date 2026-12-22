import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import Testing

struct PostgreSQLCatalogExportTests {
    private static let modern = PostgreSQLCapabilities(serverVersion: 170_011)
    private static let legacy = PostgreSQLCapabilities(serverVersion: 90_600)

    private static func catalog(
        _ recorder: CatalogReadRecorder,
        capabilities: PostgreSQLCapabilities = modern,
        catalogCapabilities: PostgreSQLCapabilities = modern
    ) -> PostgreSQLCatalogExport {
        PostgreSQLCatalogExport(
            read: recorder.postgreSQLRead,
            currentSchema: "app",
            capabilities: capabilities,
            catalogCapabilities: catalogCapabilities,
            catalogPresence: nil
        )
    }

    @Test("Routines read the listing under the catalog capabilities and keep the oid as identity")
    func routinesMapTheListing() async throws {
        let recorder = CatalogReadRecorder { _ in
            [["16401", "total", "app", "(integer)", "integer", "plpgsql", "p", "VOLATILE", "INVOKER", "owner"].cells]
        }
        let routines = try await Self.catalog(recorder, catalogCapabilities: Self.legacy).fetchRoutines(schema: nil)

        #expect(recorder.reads == [.init(
            statement: PostgreSQLObjectQueries.routineList(schema: "app", capabilities: Self.legacy),
            namesRelativeTo: nil
        )])
        let routine = try #require(routines.first)
        #expect(routine.name == "total")
        #expect(routine.kind == .procedure)
        #expect(routine.schema == "app")
        #expect(routine.returnType == "integer")
        #expect(routine.language == "plpgsql")
        #expect(routine.argumentSignature == "(integer)")
        #expect(routine.identity == "16401")
        #expect(routine.attributes.map { $0.label } == ["Volatility", "Security", "Owner"])
    }

    @Test("A routine with an oid identity reads its definition by oid")
    func routineDefinitionByOid() async throws {
        let recorder = CatalogReadRecorder { _ in [["CREATE FUNCTION app.total() ..."].cells] }
        let routine = PluginRoutineInfo(
            name: "total", kind: .function, schema: "app", argumentSignature: "()", identity: "16401"
        )
        let ddl = try await Self.catalog(recorder).fetchRoutineDDL(routine)

        #expect(ddl == "CREATE FUNCTION app.total() ...")
        #expect(recorder.statements == [PostgreSQLObjectQueries.routineDefinition(identity: "16401")])
    }

    @Test("A routine whose definition comes back empty is not found")
    func emptyRoutineDefinitionIsNotFound() async {
        let recorder = CatalogReadRecorder { _ in [[""].cells] }
        let routine = PluginRoutineInfo(name: "gone", kind: .function)
        await #expect(throws: PluginObjectSourceError.self) {
            try await Self.catalog(recorder).fetchRoutineDDL(routine)
        }
    }

    @Test("The schema-wide trigger list maps each row and falls back to the current schema")
    func triggersMapTheListing() async throws {
        let recorder = CatalogReadRecorder { _ in
            [["audit", "orders", nil, "AFTER", "INSERT", "ROW", "t", "CREATE TRIGGER audit ...", "owner"].cells]
        }
        let triggers = try await Self.catalog(recorder).fetchAllTriggers(schema: nil)

        #expect(recorder.statements == [PostgreSQLObjectQueries.triggerList(schema: "app", table: nil)])
        let trigger = try #require(triggers.first)
        #expect(trigger.name == "audit")
        #expect(trigger.table == "orders")
        #expect(trigger.schema == "app")
        #expect(trigger.definition == "CREATE TRIGGER audit ...")
        #expect(trigger.enabled == true)
        #expect(trigger.attributes == [PluginObjectAttribute(label: "Owner", value: "owner")])
    }

    @Test("Dropping a routine names its kind and argument list, qualified by its schema")
    func dropRoutineStatement() {
        let catalog = Self.catalog(CatalogReadRecorder())
        #expect(catalog.generateDropRoutineSQL(name: "total", signature: " (integer) ", schema: "sales", isFunction: true)
            == #"DROP FUNCTION IF EXISTS "sales"."total"(integer)"#)
        #expect(catalog.generateDropRoutineSQL(name: "p_proc", signature: "(integer)", schema: nil, isFunction: false)
            == #"DROP PROCEDURE IF EXISTS "app"."p_proc"(integer)"#)
    }

    @Test("Dropping a trigger names the table it is on")
    func dropTriggerStatement() {
        let catalog = Self.catalog(CatalogReadRecorder())
        #expect(catalog.generateDropTriggerSQL(name: "audit", table: "orders", schema: nil)
            == #"DROP TRIGGER IF EXISTS "audit" ON "app"."orders""#)
    }

    @Test("A table's DDL is its columns and constraints under its qualified name")
    func tableDDLAssemblesColumnsAndConstraints() async throws {
        let columns = PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "orders", capabilities: Self.modern)
        let constraints = PostgreSQLSchemaQueries.tableDDLConstraintsQuery(schema: "app", table: "orders")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case columns: return [[#""id" integer NOT NULL"#, "r"].cells, [#""note" text"#, "r"].cells]
            case constraints: return [[#"CONSTRAINT "orders_pkey" PRIMARY KEY ("id")"#].cells]
            default: return []
            }
        }
        let ddl = try await Self.catalog(recorder).fetchTableDDL(table: "orders", schema: nil)

        #expect(ddl == """
            CREATE TABLE "app"."orders" (
              "id" integer NOT NULL,
              "note" text,
              CONSTRAINT "orders_pkey" PRIMARY KEY ("id")
            );
            """)
    }

    @Test("The schema's table DDL takes three reads and gives each table the text of its own read")
    func schemaTableDDLMatchesEachTablesRead() async throws {
        let bulkColumns = PostgreSQLSchemaQueries.allTablesDDLColumnsQuery(schema: "app", capabilities: Self.modern)
        let bulkConstraints = PostgreSQLSchemaQueries.allTablesDDLConstraintsQuery(schema: "app", capabilities: Self.modern)
        let bulkIdentity = PostgreSQLTableDDL.identityQuery(schema: "app", table: nil)
        let identity: [String?] = [
            "id", "a", "app.orders_id_seq", "integer", "1", "1", "2147483647", "1", "1", "f", "p", "p", "5", "t", "app",
            "orders_id_seq"
        ]
        let tables: [(name: String, columns: [String], persistence: String, options: String?, constraints: [String])] = [
            ("orders", [#""id" integer NOT NULL"#, #""note" text"#], "p", "fillfactor='70'",
             [#"CONSTRAINT "orders_pkey" PRIMARY KEY ("id")"#]),
            ("scratch", [#""v" jsonb"#], "u", nil, []),
            ("lines", [#""order_id" integer"#, #""qty" integer DEFAULT 1"#], "p", nil,
             [#"CONSTRAINT "lines_qty_check" CHECK (qty > 0)"#, #"CONSTRAINT "lines_u" UNIQUE (order_id)"#])
        ]
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case bulkColumns:
                return tables.flatMap { table in
                    table.columns.map { ([$0, table.persistence, table.options, table.name] as [String?]).cells }
                }
            case bulkConstraints:
                return tables.flatMap { table in table.constraints.map { ([$0, table.name] as [String?]).cells } }
            case bulkIdentity:
                return [(identity + ["orders"]).cells]
            default:
                for table in tables {
                    let columns = PostgreSQLSchemaQueries.tableDDLColumnsQuery(
                        schema: "app", table: table.name, capabilities: Self.modern
                    )
                    let constraints = PostgreSQLSchemaQueries.tableDDLConstraintsQuery(schema: "app", table: table.name)
                    let shape = PostgreSQLTableDDL.shapeQuery(schema: "app", table: table.name, capabilities: Self.modern)
                    if statement == columns { return table.columns.map { ([$0, "r"] as [String?]).cells } }
                    if statement == constraints { return table.constraints.map { ([$0] as [String?]).cells } }
                    if statement == shape { return [([table.persistence, nil, nil, nil, table.options] as [String?]).cells] }
                    if statement == PostgreSQLTableDDL.identityQuery(schema: "app", table: "orders"), table.name == "orders" {
                        return [(identity + ["orders"]).cells]
                    }
                }
                return []
            }
        }
        let catalog = Self.catalog(recorder)

        let bulk = try await catalog.fetchAllTableDDL(schema: nil)
        #expect(Set(recorder.statements) == [bulkColumns, bulkConstraints, bulkIdentity])
        #expect(recorder.statements.count == 3)
        #expect(Set(bulk.keys) == ["orders", "scratch", "lines"])
        for table in tables {
            let alone = try await catalog.fetchTableDDL(table: table.name, schema: nil)
            #expect(bulk[table.name] == alone, "\(table.name)")
        }
        #expect(bulk["orders"]?.contains("\n) WITH (fillfactor='70');\n\nALTER TABLE \"app\".\"orders\" ALTER COLUMN") == true)
        #expect(bulk["scratch"]?.hasPrefix(#"CREATE UNLOGGED TABLE "app"."scratch""#) == true)
        #expect(bulk["orders"]?.contains("  CACHE 1\n  RESTART WITH 6\n);") == true)
    }

    @Test("The schema's table DDL reads only plain tables that are not partitions or inheritance children")
    func schemaTableDDLLeavesOutPartitions() {
        let modern = PostgreSQLSchemaQueries.allTablesDDLColumnsQuery(schema: "app", capabilities: Self.modern)
        let legacy = PostgreSQLSchemaQueries.allTablesDDLColumnsQuery(schema: "app", capabilities: Self.legacy)
        #expect(modern.contains("c.relkind = 'r' AND NOT c.relispartition"))
        #expect(legacy.contains("c.relkind = 'r'") && !legacy.contains("relispartition"))
        let notChild = "NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits ci WHERE ci.inhrelid = c.oid)"
        #expect(modern.contains(notChild) && legacy.contains(notChild))
        #expect(PostgreSQLSchemaQueries.allTablesDDLConstraintsQuery(schema: "app", capabilities: Self.modern).contains(notChild))
    }

    @Test("Before PostgreSQL 10 the schema's table DDL reads no identity, which the server does not have")
    func legacySchemaTableDDLReadsNoIdentity() async throws {
        let recorder = CatalogReadRecorder()
        _ = try await Self.catalog(recorder, capabilities: Self.legacy).fetchAllTableDDL(schema: nil)
        #expect(recorder.statements.count == 2)
        #expect(!recorder.statements.contains { $0.contains("pg_sequence") })
    }

    // pg_dump 18.7 wrote the same CREATE TABLE and identity statement for app.items (lanes seed).
    @Test("An identity column is created plain and then named, with its options, as pg_dump writes it")
    func tableDDLNamesTheIdentitySequence() async throws {
        let columns = PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "items", capabilities: Self.modern)
        let constraints = PostgreSQLSchemaQueries.tableDDLConstraintsQuery(schema: "app", table: "items")
        let identity = PostgreSQLTableDDL.identityQuery(schema: "app", table: "items")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case columns:
                return [
                    ["id integer NOT NULL", "r", "id", "t", nil, "t"].cells,
                    ["label text NOT NULL", "r", "label", "t", nil, "t"].cells
                ]
            case constraints: return [["CONSTRAINT items_pkey PRIMARY KEY (id)"].cells]
            case identity:
                return [[
                    "id", "a", "app.items_id_seq", "integer", "100", "5", "2147483647", "1", "3", "f", "p", "p", nil, "f",
                    "app", "items_id_seq", "items"
                ].cells]
            default: return []
            }
        }
        let ddl = try await Self.catalog(recorder).fetchTableDDL(table: "items", schema: nil)
        #expect(ddl == """
            CREATE TABLE "app"."items" (
              id integer NOT NULL,
              label text NOT NULL,
              CONSTRAINT items_pkey PRIMARY KEY (id)
            );

            ALTER TABLE "app"."items" ALTER COLUMN "id" ADD GENERATED ALWAYS AS IDENTITY (
              SEQUENCE NAME app.items_id_seq
              START WITH 100
              INCREMENT BY 5
              NO MINVALUE
              NO MAXVALUE
              CACHE 3
            );
            """)
    }

    // pg_sequence_last_value reads NULL before the first nextval and after a RESTART, so the sequence itself is read.
    @Test("An identity whose sequence was restarted ahead of any value restarts there, read from the sequence itself")
    func pendingIdentityRestartIsReadFromTheSequence() async throws {
        let identity = PostgreSQLTableDDL.identityQuery(schema: "app", table: "items")
        let position = PostgreSQLSequencePosition.query(schema: "app", sequence: "items_id_seq")
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case identity:
                return [[
                    "id", "a", "app.items_id_seq", "integer", "1", "1", "2147483647", "1", "1", "f", "p", "p", nil, "t",
                    "app", "items_id_seq", "items"
                ].cells]
            case position: return [["1001", "f"].cells]
            default: return statement.contains("quote_ident(a.attname)") ? [["id integer NOT NULL", "r"].cells] : []
            }
        }
        let ddl = try await Self.catalog(recorder).fetchTableDDL(table: "items", schema: nil)
        #expect(ddl.contains("  CACHE 1\n  RESTART WITH 1001\n);"))
        #expect(recorder.statements.contains(position))
    }

    @Test("Before PostgreSQL 10 a table's DDL reads no identity")
    func legacyTableDDLReadsNoIdentity() async throws {
        let recorder = CatalogReadRecorder { statement in
            statement.contains("quote_ident(a.attname)") ? [["id integer", "r"].cells] : []
        }
        _ = try await Self.catalog(recorder, capabilities: Self.legacy).fetchTableDDL(table: "t", schema: nil)
        #expect(!recorder.statements.contains { $0.contains("pg_sequence") })
    }

    // pg_dump 18.7 wrote app.child as: its own columns and check, INHERITS, then SET DEFAULT for the column it inherits.
    @Test("An inheritance child names its parents and lists only what it declares, as pg_dump writes it")
    func inheritanceChildDDL() async throws {
        let columns = PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "child", capabilities: Self.modern)
        let constraints = PostgreSQLSchemaQueries.tableDDLConstraintsQuery(schema: "app", table: "child")
        let shape = PostgreSQLTableDDL.shapeQuery(schema: "app", table: "child", capabilities: Self.modern)
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case columns:
                return [
                    ["id integer", "r", "id", "t", nil, "f"].cells,
                    ["note text DEFAULT 'c'::text", "r", "note", "t", "'c'::text", "f"].cells,
                    ["extra integer DEFAULT 7", "r", "extra", "f", "7", "f"].cells,
                    ["own text", "r", "own", "t", nil, "f"].cells
                ]
            case constraints: return [["CONSTRAINT child_own_check CHECK (own IS NOT NULL)"].cells]
            case shape: return [["p", nil, nil, nil, nil, "app.parent, app.other_parent"].cells]
            default: return []
            }
        }
        let ddl = try await Self.catalog(recorder).fetchTableDDL(table: "child", schema: nil)
        #expect(ddl == """
            CREATE TABLE "app"."child" (
              id integer,
              note text DEFAULT 'c'::text,
              own text,
              CONSTRAINT child_own_check CHECK (own IS NOT NULL)
            ) INHERITS (app.parent, app.other_parent);

            ALTER TABLE ONLY "app"."child" ALTER COLUMN "extra" SET DEFAULT 7;
            """)
    }

    @Test("A line break in a name stays inside the identity sequence's comment")
    func identityNoteKeepsNamesInTheComment() throws {
        let definition = try #require(PostgreSQLSequenceQueries.definitions(from: [
            ["s\nDROP TABLE t; --", "1", "1", "10", "1", "f", nil, "f", "integer", "1", "t\r\nx", "id", "i"].cells
        ]).first)
        let note = try #require(definition.identityNote(schema: "app"))
        #expect(note.components(separatedBy: .newlines).allSatisfy { $0.hasPrefix("-- ") })
    }

    @Test("An identity column's sequence exported on its own is a comment: its table's DDL creates it")
    func exportedSequencesLeaveOutIdentitySequences() async throws {
        let listing = PostgreSQLSequenceQueries.sequenceList(schema: "app", dependentOnTable: nil, source: .sequencesView)
        let recorder = CatalogReadRecorder { statement in
            guard statement == listing else { return [] }
            return [
                ["free_seq", "1", "1", "100", "1", "f", nil, "f", "bigint", "1", nil, nil, nil].cells,
                ["items_id_seq", "1", "1", "100", "1", "f", nil, "f", "integer", "1", "items", "id", "i"].cells,
                ["orders_id_seq", "1", "1", "100", "1", "f", nil, "f", "integer", "1", "orders", "id", "a"].cells
            ]
        }
        let sequences = try await Self.catalog(recorder).fetchSequences(schema: nil)
        #expect(sequences.map(\.name) == ["free_seq", "items_id_seq", "orders_id_seq"])
        #expect(sequences[1].ddl == #"-- "app"."items_id_seq" is the identity sequence of "app"."items"."id"; that table's DDL creates it."#)
        #expect(sequences[0].ddl.hasPrefix("CREATE SEQUENCE") && sequences[2].ddl.hasPrefix("CREATE SEQUENCE"))
    }

    @Test("A sequence exported on its own names its schema, so two schemas' sequences of one name both restore")
    func exportedSequencesNameTheirSchema() async throws {
        let recorder = CatalogReadRecorder { statement in
            for schema in ["sales", "audit"]
            where statement == PostgreSQLSequenceQueries.sequenceList(schema: schema, dependentOnTable: nil, source: .sequencesView) {
                return [["counter", "1", "1", "100", "1", "f", "7", "f", "bigint", "1", nil, nil, nil].cells]
            }
            return []
        }
        let catalog = Self.catalog(recorder)
        for schema in ["sales", "audit"] {
            let sequence = try #require(try await catalog.fetchSequences(schema: schema).first)
            #expect(sequence.ddl.hasPrefix(#"CREATE SEQUENCE "\#(schema)"."counter" "#))
            #expect(!sequence.ddl.contains("setval"))
            #expect(sequence.position == PluginSequencePosition(lastValue: 7, isCalled: true))
            #expect(sequence.schema == schema)
        }
    }

    @Test("A trigger is found under its own spelling, not one Swift's String equates with it")
    func objectsAreMatchedByBytes() async throws {
        let (composed, decomposed) = ("caf\u{E9}", "cafe\u{301}")
        let triggers = PostgreSQLObjectQueries.triggerList(schema: "app", table: "orders")
        let recorder = CatalogReadRecorder { statement in
            guard statement == triggers else { return [] }
            return [composed, decomposed].map { (name: String) in
                [name, "orders", "app", "AFTER", "INSERT", "ROW", "O", "CREATE TRIGGER \(name)"].cells
            }
        }
        let trigger = PluginTriggerInfo(name: decomposed, table: "orders", schema: "app", timing: "", event: "", statement: "")
        let ddl = try await Self.catalog(recorder).fetchTriggerDDL(trigger)
        #expect(Array(ddl.unicodeScalars) == Array("CREATE TRIGGER \(decomposed)".unicodeScalars))
    }

    @Test("A table's own identity sequence is never created ahead of it; another table's, which a default reads, still is")
    func ownIdentitySequenceIsNotADependentSequence() async throws {
        let dependent = PostgreSQLSequenceQueries.sequenceList(schema: "app", dependentOnTable: "idref", source: .sequencesView)
        let recorder = CatalogReadRecorder { statement in
            guard statement == dependent else { return [] }
            return [
                ["allocator_id_seq", "1", "1", "2147483647", "1", "f", nil, "f", "integer", "1", "allocator", "id", "i"].cells,
                ["idref_id_seq", "1", "1", "2147483647", "1", "f", nil, "f", "integer", "1", "idref", "id", "i"].cells,
                ["idref_n_seq", "1", "1", "2147483647", "1", "f", nil, "f", "integer", "1", "idref", "n", "a"].cells
            ]
        }
        let catalog = Self.catalog(recorder)
        #expect(try await catalog.fetchDependentSequences(table: "idref", schema: nil).map { $0.name }
            == ["allocator_id_seq", "idref_n_seq"])
        let standalone = try await catalog.fetchStandaloneTableDDL(table: "idref", schema: nil)
        #expect(standalone.before.count == 2)
        #expect(!standalone.before.contains { $0.contains("idref_id_seq") })
    }

    @Test("The inheritance read gives each table its parents in INHERITS order and every table below it")
    func inheritanceByTable() async throws {
        let parentsQuery = PostgreSQLTableDDL.parentsQuery(schema: "app", capabilities: Self.modern)
        let descendantsQuery = PostgreSQLTableDDL.descendantsQuery(schema: "app", capabilities: Self.modern)
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case parentsQuery:
                return [
                    ["app", "parent", "child"].cells,
                    ["base", "other_parent", "child"].cells,
                    ["app", "child", "grandchild"].cells
                ]
            case descendantsQuery:
                return [
                    ["app", "child", "parent"].cells,
                    ["app", "grandchild", "parent"].cells,
                    ["app", "grandchild", "child"].cells
                ]
            default: return []
            }
        }
        let inheritance = try await Self.catalog(recorder).fetchAllTableInheritance(schema: nil)
        #expect(inheritance["child"] == PluginTableInheritance(
            parents: [
                ForeignKeyTopologicalSort.Table(name: "parent", schema: "app"),
                ForeignKeyTopologicalSort.Table(name: "other_parent", schema: "base")
            ],
            descendants: [ForeignKeyTopologicalSort.Table(name: "grandchild", schema: "app")]
        ))
        #expect(inheritance["parent"]?.parents.isEmpty == true)
        #expect(inheritance["parent"]?.descendants.map(\.name) == ["child", "grandchild"])
        #expect(inheritance["grandchild"]?.descendants.isEmpty == true)
    }

    @Test("A parent and a child whose names differ only in Unicode form fail the read rather than merge")
    func inheritanceTwinSpellingsThrow() async {
        let parentsQuery = PostgreSQLTableDDL.parentsQuery(schema: "app", capabilities: Self.modern)
        let descendantsQuery = PostgreSQLTableDDL.descendantsQuery(schema: "app", capabilities: Self.modern)
        let recorder = CatalogReadRecorder { statement in
            switch statement {
            case parentsQuery: return [["app", "zbase", "cafe\u{301}"].cells]
            case descendantsQuery: return [["app", "kid", "caf\u{E9}"].cells]
            default: return []
            }
        }
        await #expect(throws: PluginCatalogNameCollision.self) {
            try await Self.catalog(recorder).fetchAllTableInheritance(schema: nil)
        }
    }

    @Test("A parent read without every descendant is ONLY; without some, it keeps the rest by tableoid")
    func rowSourceLeavesOutDescendants() {
        #expect(PostgreSQLCatalogExport.rowSource(of: #""app"."p""#, excludingDescendants: nil)
            == PluginRowSource(from: #"ONLY "app"."p""#))
        #expect(PostgreSQLCatalogExport.rowSource(of: #""app"."p""#, excludingDescendants: []) == nil)
        #expect(PostgreSQLCatalogExport.rowSource(of: #""app"."p""#, excludingDescendants: [#""app"."it's""#])
            == PluginRowSource(
                from: #""app"."p""#,
                condition: #"tableoid OPERATOR(pg_catalog.<>) ALL (ARRAY['"app"."it''s"'::pg_catalog.regclass]::pg_catalog.oid[])"#
            ))
        let descendants = PostgreSQLTableDDL.descendantsQuery(schema: "o'rders", capabilities: Self.modern)
        #expect(descendants.contains("WITH RECURSIVE below") && descendants.contains("'o''rders'"))
        #expect(PostgreSQLCatalogQualificationTests.unqualifiedCalls(in: descendants).isEmpty)
    }

    @Test("A view reached as a table answers with its own definition")
    func tableDDLOfAViewIsTheView() async throws {
        let columns = PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "v", capabilities: Self.modern)
        let view = PostgreSQLViewDefinition.catalogQuery(name: "v", schema: "app")
        let recorder = CatalogReadRecorder { statement in
            statement == columns ? [[#""id" integer"#, "v"].cells] : []
        }
        await #expect(throws: PostgreSQLCatalogReadError.self) {
            try await Self.catalog(recorder).fetchTableDDL(table: "v", schema: nil)
        }
        #expect(recorder.statements.contains(view))
    }

    @Test("A table with no columns read fails with the driver's message")
    func tableDDLWithoutColumnsFails() async {
        let recorder = CatalogReadRecorder()
        do {
            _ = try await Self.catalog(recorder).fetchTableDDL(table: "orders", schema: nil)
            Issue.record("Expected a failure")
        } catch {
            #expect(error.localizedDescription == "Failed to fetch DDL for table 'orders'")
        }
    }

    @Test("Column spellings read relative to the table's schema, every other column read pinned")
    func columnSpellingsReadRelativeToTheSchema() async throws {
        let recorder = CatalogReadRecorder()
        _ = try await Self.catalog(recorder).fetchColumns(table: "orders", schema: "sales")

        let spelling = PostgreSQLSchemaQueries.columnSpellingQuery(schema: "sales", table: "orders", capabilities: Self.modern)
        #expect(recorder.reads.filter { $0.namesRelativeTo != nil } == [.init(statement: spelling, namesRelativeTo: "sales")])
    }

    @Test("A column's identity carries its kind, start and increment from the column read")
    func columnIdentityCarriesItsOptions() async throws {
        let recorder = CatalogReadRecorder { statement in
            guard statement.contains("cols.identity_start") else { return [] }
            return [
                [
                    "id", "integer", "NO", nil, nil, nil, "int4", "YES", "a", "", "pg_catalog", nil, nil, nil, "1000", "5"
                ].cells,
                ["note", "text", "YES", nil, nil, nil, "text", "NO", "", "", "pg_catalog", nil, nil, nil, nil, nil].cells
            ]
        }
        let columns = try await Self.catalog(recorder).fetchColumns(table: "orders", schema: "sales")

        #expect(columns.map(\.identity) == [PluginIdentityOptions(seed: "1000", increment: "5", kind: .always), nil])
    }

    @Test("All foreign keys group by their table")
    func allForeignKeysGroupByTable() async throws {
        let recorder = CatalogReadRecorder { _ in
            [
                ["orders", "orders_customer_fkey", "customer_id", "customers", "id", "app", "CASCADE", nil].cells,
                ["lines", "lines_order_fkey", "order_id", "orders", "id", "app", nil, nil].cells
            ]
        }
        let grouped = try await Self.catalog(recorder).fetchAllForeignKeys(schema: nil)

        #expect(recorder.statements == [
            PostgreSQLForeignKeyQueries.foreignKeyList(schema: "app", table: nil, capabilities: Self.modern)
        ])
        #expect(grouped["orders"]?.map { $0.name } == ["orders_customer_fkey"])
        #expect(grouped["orders"]?.first?.onDelete == "CASCADE")
        #expect(grouped["lines"]?.first?.onUpdate == "NO ACTION")
    }

    @Test("A composite key reads the same from the table's own read and the schema's")
    func compositeKeyReadsAlike() async throws {
        let recorder = CatalogReadRecorder { _ in
            [
                ["lines", "lines_order_fkey", "order_id", "orders", "id", "app", "CASCADE", nil].cells,
                ["lines", "lines_order_fkey", "order_version", "orders", "version", "app", "CASCADE", nil].cells
            ]
        }
        let catalog = Self.catalog(recorder)
        let fields: (PluginForeignKeyInfo) -> [String] = {
            [$0.name, $0.column, $0.referencedTable, $0.referencedColumn, $0.referencedSchema ?? "", $0.onDelete, $0.onUpdate]
        }

        let single = try await catalog.fetchForeignKeys(table: "lines", schema: nil)
        let bulk = try await catalog.fetchAllForeignKeys(schema: nil)["lines"] ?? []

        #expect(single.map { $0.column } == ["order_id", "order_version"])
        #expect(single.map(fields) == bulk.map(fields))
    }

    // Measured on 17.11: per column, `(a mood, b mood)` read `{happy,happy,sad,sad}` and the CREATE TYPE failed the restore.
    @Test("A table's enum types are aggregated once per type, however many columns use one")
    func dependentEnumTypesAggregateEachTypeOnce() {
        let sql = PostgreSQLSchemaQueries.dependentEnumTypes(schema: "app", table: "orders")
        #expect(sql.contains("SELECT DISTINCT a.atttypid"))
        #expect(sql.contains("JOIN pg_catalog.pg_type t ON t.oid = used.atttypid"))
        #expect(!sql.contains("JOIN pg_catalog.pg_type t ON t.oid = a.atttypid"))
    }

    @Test("The approximate row count reads the planner's estimate")
    func approximateRowCount() async throws {
        let recorder = CatalogReadRecorder { _ in [["1200"].cells] }
        let count = try await Self.catalog(recorder).fetchApproximateRowCount(table: "orders", schema: nil)

        #expect(recorder.statements == [PostgreSQLSchemaQueries.approximateRowCount(schema: "app", table: "orders")])
        #expect(count == PostgreSQLSchemaQueries.rowEstimate(reltuples: "1200").map { Int($0) })
    }

    @Test("Grants render per object for the quoted grantee")
    func grantStatements() {
        let changeSet = PluginPrincipalChangeSet(
            principal: PluginPrincipalRef(name: "reader"),
            grantsToAdd: [
                PluginGrantInfo(privilege: "SELECT", scope: .table(database: "db", schema: "app", table: "orders")),
                PluginGrantInfo(privilege: "USAGE", scope: .schema(database: "db", schema: "app"), isGrantable: true)
            ]
        )
        #expect(PostgreSQLCatalogExport.generateGrantSQL(changeSet: changeSet) == [
            #"GRANT SELECT ON TABLE "app"."orders" TO "reader""#,
            #"GRANT USAGE ON SCHEMA "app" TO "reader" WITH GRANT OPTION"#
        ])
    }

    @Test("Table DDL leaves foreign keys to the statements after the rows")
    func foreignKeysFollowTheRows() {
        #expect(!PostgreSQLCatalogExport.tableDDLIncludesForeignKeys)
    }

    @Test("A session scope relaxing foreign keys opens nothing and runs nothing")
    func relaxedForeignKeysOpenNoScope() async throws {
        let recorder = CatalogReadRecorder()
        let scope = PostgreSQLSessionScope(
            setting: { statement, _ in try await recorder.postgreSQLRead(statement.sql, nil) },
            transactionState: { .idle }
        )
        #expect(try await scope.open(for: .relaxedForeignKeys) == nil)
        #expect(recorder.reads.isEmpty)
    }

    @Test("A preserve scope sends nothing inside an aborted transaction")
    func preserveScopeSkipsAnAbortedTransaction() async throws {
        let recorder = CatalogReadRecorder()
        let scope = PostgreSQLSessionScope(
            setting: { statement, _ in try await recorder.postgreSQLRead(statement.sql, nil) },
            transactionState: { .abortedTransaction }
        )
        #expect(try await scope.open(for: .preserve) == nil)
        #expect(recorder.reads.isEmpty)
    }
}
