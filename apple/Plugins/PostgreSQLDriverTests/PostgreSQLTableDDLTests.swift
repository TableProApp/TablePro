import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import Testing

struct PostgreSQLTableDDLTests {
    private static let modern = PostgreSQLCapabilities(serverVersion: 170_011)
    private static let columns = ["id integer NOT NULL", "created_at date NOT NULL"]

    @Test("A plain table keeps the statement it always had")
    func plainTable() {
        let ddl = PostgreSQLTableDDL.script(
            name: "\"public\".\"orders\"", definitions: Self.columns, shape: PostgreSQLTableDDL.Shape(), partitions: []
        )
        #expect(ddl == """
            CREATE TABLE "public"."orders" (
              id integer NOT NULL,
              created_at date NOT NULL
            );
            """)
    }

    @Test("A partitioned table says how it is partitioned and creates its partitions")
    func partitionedTable() {
        let shape = PostgreSQLTableDDL.shape(from: ["p", "RANGE (created_at)", nil, nil])
        let partitions = [
            ["public.events_2024", "public.events", "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')", nil, "p"],
            ["public.events_rest", "public.events", "DEFAULT", nil, "p"]
        ].compactMap { PostgreSQLTableDDL.partition(from: $0) }

        let ddl = PostgreSQLTableDDL.script(
            name: "\"public\".\"events\"", definitions: Self.columns, shape: shape, partitions: partitions
        )

        #expect(ddl == """
            CREATE TABLE "public"."events" (
              id integer NOT NULL,
              created_at date NOT NULL
            ) PARTITION BY RANGE (created_at);

            CREATE TABLE public.events_2024 PARTITION OF public.events FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');

            CREATE TABLE public.events_rest PARTITION OF public.events DEFAULT;
            """)
    }

    @Test("A partition that is partitioned again carries its own key")
    func subPartition() throws {
        let partition = try #require(PostgreSQLTableDDL.partition(
            from: ["public.events_eu", "public.events", "FOR VALUES IN ('eu')", "HASH (id)", "p"]
        ))
        #expect(PostgreSQLTableDDL.createPartition(partition)
            == "CREATE TABLE public.events_eu PARTITION OF public.events FOR VALUES IN ('eu') PARTITION BY HASH (id);")
    }

    @Test("A partition asked for by name is created as a partition of its parent")
    func partitionByName() {
        let shape = PostgreSQLTableDDL.shape(
            from: ["p", nil, "FOR VALUES FROM (1) TO (100)", "public.events"]
        )
        let ddl = PostgreSQLTableDDL.script(
            name: "\"public\".\"events_1\"", definitions: Self.columns, shape: shape, partitions: []
        )
        #expect(ddl == "CREATE TABLE \"public\".\"events_1\" PARTITION OF public.events FOR VALUES FROM (1) TO (100);")
    }

    @Test("An unlogged table and an unlogged partition stay unlogged")
    func unlogged() throws {
        let shape = PostgreSQLTableDDL.shape(from: ["u", nil, nil, nil])
        #expect(PostgreSQLTableDDL.createTable(name: "t", definitions: ["id integer"], shape: shape)
            == "CREATE UNLOGGED TABLE t (\n  id integer\n);")
        let partition = try #require(PostgreSQLTableDDL.partition(from: ["s.p1", "s.p", "DEFAULT", "", "u"]))
        #expect(PostgreSQLTableDDL.createPartition(partition) == "CREATE UNLOGGED TABLE s.p1 PARTITION OF s.p DEFAULT;")
    }

    @Test("A partitioned table is never written unlogged, and its partitions keep theirs")
    func unloggedPartitionedParent() throws {
        let shape = PostgreSQLTableDDL.shape(from: ["u", "RANGE (id)", nil, nil])
        #expect(PostgreSQLTableDDL.createTable(name: "t", definitions: ["id integer"], shape: shape)
            == "CREATE TABLE t (\n  id integer\n) PARTITION BY RANGE (id);")

        let leaf = try #require(PostgreSQLTableDDL.partition(from: ["s.p1", "s.p", "DEFAULT", nil, "u"]))
        #expect(PostgreSQLTableDDL.createPartition(leaf) == "CREATE UNLOGGED TABLE s.p1 PARTITION OF s.p DEFAULT;")

        let branch = try #require(PostgreSQLTableDDL.partition(from: ["s.p2", "s.p", "DEFAULT", "HASH (id)", "u"]))
        #expect(PostgreSQLTableDDL.createPartition(branch)
            == "CREATE TABLE s.p2 PARTITION OF s.p DEFAULT PARTITION BY HASH (id);")
    }

    @Test("A shape read that failed or found nothing leaves a plain table")
    func failedShapeRead() {
        #expect(PostgreSQLTableDDL.shape(fromRows: nil) == PostgreSQLTableDDL.Shape())
        #expect(PostgreSQLTableDDL.shape(fromRows: []) == PostgreSQLTableDDL.Shape())
        #expect(PostgreSQLTableDDL.shape(fromRows: [["u", nil, nil, nil]]).isUnlogged)
    }

    @Test("A row with no catalog answer reads as a plain table")
    func missingShape() {
        #expect(PostgreSQLTableDDL.shape(from: []) == PostgreSQLTableDDL.Shape())
        #expect(PostgreSQLTableDDL.shape(from: ["p", "", "", ""]) == PostgreSQLTableDDL.Shape())
        #expect(PostgreSQLTableDDL.partition(from: ["s.p1", "s.p", nil, nil, "p"]) == nil)
    }

    @Test("Before PostgreSQL 10 the shape read names no partition catalog")
    func legacyShapeQuery() {
        let sql = PostgreSQLTableDDL.shapeQuery(
            schema: "public", table: "orders", capabilities: PostgreSQLCapabilities(serverVersion: 90_124)
        )
        #expect(sql.contains("c.relpersistence"))
        #expect(!sql.contains("relispartition"))
        #expect(!sql.contains("pg_get_partkeydef"))
        #expect(!sql.contains("relpartbound"))
    }

    @Test("The shape read asks for the key, the bound and the parent")
    func modernShapeQuery() {
        let sql = PostgreSQLTableDDL.shapeQuery(schema: "public", table: "orders", capabilities: Self.modern)
        #expect(sql.contains("pg_catalog.pg_get_partkeydef(c.oid)"))
        #expect(sql.contains("pg_catalog.pg_get_expr(c.relpartbound, c.oid)"))
        #expect(sql.contains("i.inhrelid = c.oid"))
    }

    @Test("Both reads call built-ins through pg_catalog and quote the names they are given")
    func readsAreQualifiedAndQuoted() {
        let hostile = "o'rders"
        let statements = [
            PostgreSQLTableDDL.shapeQuery(schema: hostile, table: hostile, capabilities: Self.modern),
            PostgreSQLTableDDL.partitionTreeQuery(schema: hostile, table: hostile),
            PostgreSQLTableDDL.partitionElementsQuery(
                schema: hostile, table: hostile, scope: .below, capabilities: Self.modern
            ),
            PostgreSQLTableDDL.partitionElementsQuery(
                schema: hostile, table: hostile, scope: .itself, capabilities: Self.modern
            ),
            PostgreSQLTableDDL.partitionIndexesQuery(schema: hostile, table: hostile),
            PostgreSQLTableDDL.partitionCommentsQuery(schema: hostile, table: hostile)
        ]
        for sql in statements {
            #expect(PostgreSQLCatalogQualificationTests.unqualifiedCalls(in: sql).isEmpty, "\(sql)")
            #expect(sql.contains("'o''rders'"))
            #expect(!sql.contains("'o'rders'"))
        }
    }

    @Test("The partition tree lists a parent before its own partitions, foreign ones included")
    func partitionTreeOrder() {
        let sql = PostgreSQLTableDDL.partitionTreeQuery(schema: "public", table: "events")
        #expect(sql.contains("WITH RECURSIVE"))
        #expect(sql.contains("ORDER BY parts.depth"))
        #expect(sql.contains("c.relkind IN ('r', 'p', 'f')"))
    }

    @Test("A foreign table partition's comments are left out with it")
    func foreignPartitionCommentsAreLeftOut() {
        let sql = PostgreSQLTableDDL.partitionCommentsQuery(schema: "public", table: "events")
        #expect(sql.components(separatedBy: "WHERE c.relkind <> 'f'").count == 3)
    }

    // Each statement below was replayed on PostgreSQL 18 into an empty database and recreated the partition as read.
    @Test("A partition's own defaults, NOT NULLs and constraints go in its element list")
    func partitionElements() throws {
        var partition = try #require(PostgreSQLTableDDL.partition(
            from: ["public.events_2025", "public.events", "FOR VALUES FROM ('2025-01-01') TO ('2026-01-01')", "HASH (id)", "p"]
        ))
        partition.elements = PostgreSQLTableDDL.elementsByPartition([
            ["public.events_2025", "user_id WITH OPTIONS NOT NULL"],
            ["public.events_2025", "note WITH OPTIONS DEFAULT 'y'::text"],
            ["public.events_2024", "CONSTRAINT ck_2024 CHECK (user_id > 0)"]
        ])["public.events_2025"] ?? []
        #expect(PostgreSQLTableDDL.createPartition(partition) == """
            CREATE TABLE public.events_2025 PARTITION OF public.events (
              user_id WITH OPTIONS NOT NULL,
              note WITH OPTIONS DEFAULT 'y'::text
            ) FOR VALUES FROM ('2025-01-01') TO ('2026-01-01') PARTITION BY HASH (id);
            """)
    }

    @Test("A partition asked for by name keeps its own element list")
    func partitionByNameKeepsElements() {
        var shape = PostgreSQLTableDDL.shape(from: ["p", nil, "FOR VALUES FROM (1) TO (100)", "public.events"])
        shape.partitionElements = ["CONSTRAINT ck CHECK (id > 0)"]
        #expect(PostgreSQLTableDDL.createTable(name: "public.events_1", definitions: Self.columns, shape: shape)
            == "CREATE TABLE public.events_1 PARTITION OF public.events (\n  CONSTRAINT ck CHECK (id > 0)\n) FOR VALUES FROM (1) TO (100);")
    }

    // The export reads a foreign partition's rows through the parent; replayed into it, they would go to the server.
    @Test("A foreign table partition is written as a comment that names its server and options")
    func foreignPartition() throws {
        var partition = try #require(PostgreSQLTableDDL.partition(from: [
            "public.logs_old", "public.logs", "FOR VALUES FROM (MINVALUE) TO ('2025-01-01')", nil, "p",
            "remote_srv", "schema_name 'public', table_name 'old''logs'"
        ]))
        partition.elements = ["at WITH OPTIONS DEFAULT '2000-01-01'::date"]
        let ddl = PostgreSQLTableDDL.createPartition(partition)
        #expect(ddl == """
            -- public.logs_old is a foreign table partition on server remote_srv, left out so a restore writes nothing
            -- to that server. Rows exported for it have no partition until it is created:
            -- CREATE FOREIGN TABLE public.logs_old PARTITION OF public.logs (
            --   at WITH OPTIONS DEFAULT '2000-01-01'::date
            -- ) FOR VALUES FROM (MINVALUE) TO ('2025-01-01') SERVER remote_srv OPTIONS (schema_name 'public', table_name 'old''logs');
            """)
        #expect(ddl.split(separator: "\n").allSatisfy { $0.hasPrefix("-- ") })

        let bare = try #require(PostgreSQLTableDDL.partition(
            from: ["public.l", "public.logs", "DEFAULT", nil, "p", "\"Srv\"", nil]
        ))
        #expect(PostgreSQLTableDDL.createPartition(bare).hasSuffix(
            "-- CREATE FOREIGN TABLE public.l PARTITION OF public.logs DEFAULT SERVER \"Srv\";"
        ))

        let hostile = try #require(PostgreSQLTableDDL.partition(
            from: ["public.\"a\rDROP TABLE t; --\"", "public.logs", "DEFAULT", nil, "p", "s", nil]
        ))
        let lines = PostgreSQLTableDDL.createPartition(hostile).components(separatedBy: .newlines)
        #expect(lines.allSatisfy { $0.hasPrefix("-- ") })
    }

    @Test("A partition's own indexes and comments follow every partition")
    func partitionIndexesAndComments() {
        let shape = PostgreSQLTableDDL.shape(from: ["p", "RANGE (created_at)", nil, nil])
        let partitions = [
            ["public.events_2024", "public.events", "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')", nil, "p"]
        ].compactMap { PostgreSQLTableDDL.partition(from: $0) }
        let comments = PostgreSQLTableDDL.partitionComments([
            ["public.events_2024", "r", nil, "year 2024"],
            ["public.events_2024", "r", "note", "it's a note"],
            [nil, "r", nil, "dropped"]
        ])

        let ddl = PostgreSQLTableDDL.script(
            name: "\"public\".\"events\"",
            definitions: Self.columns,
            shape: shape,
            partitions: partitions,
            partitionIndexes: [
                "CREATE INDEX events_2024_user_id_idx ON public.events_2024 USING btree (user_id)",
                "CREATE INDEX events_2025_user_id_idx ON ONLY public.events_2025 USING btree (user_id)"
            ],
            partitionComments: comments
        )

        #expect(ddl.hasSuffix("""
            CREATE TABLE public.events_2024 PARTITION OF public.events FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');

            CREATE INDEX events_2024_user_id_idx ON public.events_2024 USING btree (user_id);

            CREATE INDEX events_2025_user_id_idx ON public.events_2025 USING btree (user_id);

            COMMENT ON TABLE public.events_2024 IS 'year 2024';

            COMMENT ON COLUMN public.events_2024."note" IS 'it''s a note';
            """))
    }

    // pg_dump 18.7 wrote these two statements for the same identity columns (lanes seed: app.items).
    @Test("An identity column's sequence is named and set the way pg_dump writes it after the table")
    func identityStatementMatchesPgDump() throws {
        let always = try #require(PostgreSQLTableDDL.IdentitySequence(
            row: ["id", "a", "app.items_id_seq", "integer", "100", "5", "2147483647", "1", "3", "f", "p", "p"],
            capabilities: Self.modern
        ))
        #expect(always.statement(table: "app.items") == """
            ALTER TABLE app.items ALTER COLUMN "id" ADD GENERATED ALWAYS AS IDENTITY (
              SEQUENCE NAME app.items_id_seq
              START WITH 100
              INCREMENT BY 5
              NO MINVALUE
              NO MAXVALUE
              CACHE 3
            );
            """)

        let byDefault = try #require(PostgreSQLTableDDL.IdentitySequence(
            row: ["Big Id", "d", #"app."Custom Big Seq""#, "bigint", "1", "1", "9223372036854775807", "1", "1", "f", "p", "p"],
            capabilities: Self.modern
        ))
        #expect(byDefault.statement(table: "app.items").hasPrefix(
            #"ALTER TABLE app.items ALTER COLUMN "Big Id" ADD GENERATED BY DEFAULT AS IDENTITY ("#
                + "\n  SEQUENCE NAME app.\"Custom Big Seq\"\n  START WITH 1"
        ))
    }

    @Test("Bounds are written only where they are not the type's own in the sequence's direction, and CYCLE stays")
    func identityBoundsFollowTypeAndDirection() throws {
        let descending = try #require(PostgreSQLTableDDL.IdentitySequence(
            row: ["n", "a", "s.n_seq", "smallint", "-1", "-1", "-1", "-32768", "1", "t", "p", "p"],
            capabilities: Self.modern
        ))
        let statement = descending.statement(table: "s.t")
        #expect(statement.contains("NO MINVALUE\n  NO MAXVALUE\n  CACHE 1\n  CYCLE\n);"))

        let bounded = try #require(PostgreSQLTableDDL.IdentitySequence(
            row: ["n", "a", "s.n_seq", "integer", "10", "1", "500", "10", "1", "f", "p", "p"],
            capabilities: Self.modern
        ))
        #expect(bounded.statement(table: "s.t").contains("MINVALUE 10\n  MAXVALUE 500\n"))
    }

    // Measured on 18.7: RESTART WITH inside the identity clause sets the sequence in the step that creates it.
    @Test("An identity sequence that moved restarts at its next value inside its identity clause; a fresh one does not")
    func identityRestartsWhereItStood() throws {
        var row: [String?] = [
            "id", "a", "app.items_id_seq", "integer", "100", "5", "500", "1", "1", "f", "p", "p", "140", "t", "app",
            "items_id_seq"
        ]
        let called = try #require(PostgreSQLTableDDL.IdentitySequence(row: row, capabilities: Self.modern))
        #expect(!called.needsPositionRead)
        #expect(called.statement(table: "app.items").hasSuffix("  CACHE 1\n  RESTART WITH 145\n);"))

        row[12] = nil
        var pending = try #require(PostgreSQLTableDDL.IdentitySequence(row: row, capabilities: Self.modern))
        #expect(pending.needsPositionRead)
        #expect(!pending.statement(table: "app.items").contains("RESTART"))
        pending.position = PostgreSQLSequencePosition(lastValue: 100, isCalled: false)
        #expect(!pending.statement(table: "app.items").contains("RESTART"))
        pending.position = PostgreSQLSequencePosition(lastValue: 7, isCalled: false)
        #expect(pending.statement(table: "app.items").hasSuffix("  RESTART WITH 7\n);"))
        // At its bound with no CYCLE the next nextval fails, which a restart cannot say: the export's last step sets it.
        pending.position = PostgreSQLSequencePosition(lastValue: 500, isCalled: true)
        #expect(!pending.statement(table: "app.items").contains("RESTART"))

        row[13] = "f"
        #expect(try #require(PostgreSQLTableDDL.IdentitySequence(row: row, capabilities: Self.modern)).needsPositionRead == false)
    }

    @Test("A catalog value that is not an integer writes no identity statement")
    func identityRejectsNonIntegers() {
        let row: [String?] = ["n", "a", "s.n_seq", "integer", "1; DROP TABLE t", "1", "10", "1", "1", "f", "p", "p"]
        #expect(PostgreSQLTableDDL.IdentitySequence(row: row, capabilities: Self.modern) == nil)
        #expect(PostgreSQLTableDDL.IdentitySequence(
            row: ["n", "x", "s.n_seq", "integer", "1", "1", "10", "1", "1", "f", "p", "p"], capabilities: Self.modern
        ) == nil)
    }

    @Test("A sequence whose persistence is not its table's says so, from PostgreSQL 15 only")
    func identityPersistence() throws {
        let row: [String?] = ["n", "a", "s.n_seq", "integer", "1", "1", "2147483647", "1", "1", "f", "p", "u"]
        let modern = try #require(PostgreSQLTableDDL.IdentitySequence(row: row, capabilities: Self.modern))
        #expect(modern.statement(table: "s.t").contains("SEQUENCE NAME s.n_seq\n  LOGGED\n  START WITH 1"))
        let v14 = try #require(PostgreSQLTableDDL.IdentitySequence(
            row: row, capabilities: PostgreSQLCapabilities(serverVersion: 140_025)
        ))
        #expect(!v14.statement(table: "s.t").contains("LOGGED"))
    }

    @Test("The identity read follows the identity column's own sequence and quotes the names it is given")
    func identityQuery() {
        let sql = PostgreSQLTableDDL.identityQuery(schema: "o'rders", table: "o'rders")
        #expect(sql.contains("dep.deptype = 'i'"))
        #expect(sql.contains("JOIN pg_catalog.pg_sequence ps ON ps.seqrelid = s.oid"))
        #expect(sql.contains("'o''rders'"))
        #expect(PostgreSQLCatalogQualificationTests.unqualifiedCalls(in: sql).isEmpty)
        #expect(!PostgreSQLTableDDL.identityQuery(schema: "app", table: nil).contains("c.relname ="))
    }

    @Test("An inheritance child names its parents after its own columns")
    func inheritsClause() {
        let shape = PostgreSQLTableDDL.shape(from: ["p", nil, nil, nil, nil, "app.parent, app.other_parent"])
        #expect(PostgreSQLTableDDL.createTable(name: "app.child", definitions: ["own text"], shape: shape)
            == "CREATE TABLE app.child (\n  own text\n) INHERITS (app.parent, app.other_parent);")
        #expect(PostgreSQLTableDDL.createTable(name: "app.child", definitions: [], shape: shape)
            == "CREATE TABLE app.child (\n) INHERITS (app.parent, app.other_parent);")
        #expect(PostgreSQLTableDDL.shape(from: ["p", nil, nil, nil, nil, nil]).inheritsFrom == nil)
    }

    @Test("A column a child only inherits is left out, with its own NOT NULL and default set apart as pg_dump does")
    func inheritedColumns() throws {
        let columns = try [
            ["id integer NOT NULL", "r", "id", "t", nil, "f"],
            ["note text DEFAULT 'c'::text", "r", "note", "t", "'c'::text", "f"],
            ["extra integer", "r", "extra", "f", "7", "f"],
            ["code text NOT NULL", "r", "code", "f", nil, "t"],
            ["dropped integer", "r", "dropped", "f", "NULL", "f"],
            ["own text", "r", "own", "t", nil, "f"]
        ].map { try #require(PostgreSQLTableDDL.Column(row: $0)) }
        let shape = PostgreSQLTableDDL.Shape(inheritsFrom: "app.parent")

        let v18 = PostgreSQLTableDDL.columnDefinitions(
            columns, table: "app.child", shape: shape, capabilities: PostgreSQLCapabilities(serverVersion: 180_007)
        )
        #expect(v18.definitions == [
            "id integer NOT NULL", "note text DEFAULT 'c'::text", #"NOT NULL "code""#, "own text"
        ])
        #expect(v18.afterCreate == [
            #"ALTER TABLE ONLY app.child ALTER COLUMN "extra" SET DEFAULT 7;"#,
            #"ALTER TABLE ONLY app.child ALTER COLUMN "dropped" SET DEFAULT NULL;"#
        ])

        let v17 = PostgreSQLTableDDL.columnDefinitions(columns, table: "app.child", shape: shape, capabilities: Self.modern)
        #expect(v17.definitions == ["id integer NOT NULL", "note text DEFAULT 'c'::text", "own text"])
        #expect(v17.afterCreate.first == #"ALTER TABLE ONLY app.child ALTER COLUMN "code" SET NOT NULL;"#)
        #expect(v17.afterCreate.count == 3)
    }

    // pg_dump 18.7 wrote ge_child with no columns, so a replay computed y with the parent's x + 1.
    @Test("A generation expression a child changed on a column it inherits is set after the CREATE")
    func changedGenerationExpression() throws {
        let column = try #require(PostgreSQLTableDDL.Column(
            row: ["y integer GENERATED ALWAYS AS ((x + 2)) STORED", "r", "y", "f", nil, "f", "(x + 2)"]
        ))
        let written = PostgreSQLTableDDL.columnDefinitions(
            [column], table: "app.ge_child", shape: PostgreSQLTableDDL.Shape(inheritsFrom: "app.ge_parent"),
            capabilities: Self.modern
        )
        #expect(written.definitions.isEmpty)
        #expect(written.afterCreate == [#"ALTER TABLE app.ge_child ALTER COLUMN "y" SET EXPRESSION AS ((x + 2));"#])
        let changed = "CASE WHEN a.attgenerated IN ('s', 'v') AND NOT"
        let v16 = PostgreSQLCapabilities(serverVersion: 160_004)
        #expect(!PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "t", capabilities: v16).contains(changed))
        #expect(PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "t", capabilities: Self.modern).contains(changed))
    }

    // pg_dump 18.7 wrote app.nic as `CONSTRAINT nic_x_nn NOT NULL x NO INHERIT, NOT NULL y` inside its CREATE.
    @Test("From 18 an inherited column's own NOT NULL keeps its name and NO INHERIT")
    func namedNoInheritNotNull() throws {
        let columns = try [
            ["x integer", "r", "x", "f", nil, "t", nil, nil, "t", "CONSTRAINT nic_x_nn "],
            ["y integer", "r", "y", "f", nil, "t", nil, nil, "f", nil]
        ].map { try #require(PostgreSQLTableDDL.Column(row: $0)) }
        let written = PostgreSQLTableDDL.columnDefinitions(
            columns, table: "app.nic", shape: PostgreSQLTableDDL.Shape(inheritsFrom: "app.nip"),
            capabilities: PostgreSQLCapabilities(serverVersion: 180_007)
        )
        #expect(written.definitions == [#"CONSTRAINT nic_x_nn NOT NULL "x" NO INHERIT"#, #"NOT NULL "y""#])
        #expect(written.afterCreate.isEmpty)
    }

    @Test("A default that reads the table's own identity sequence is left out of the column and set after the identity")
    func ownIdentityReadingDefault() throws {
        let column = try #require(PostgreSQLTableDDL.Column(
            row: ["other bigint", "r", "other", "t", nil, "f", nil, "nextval('app.idref_id_seq'::regclass)", "f", nil]
        ))
        #expect(PostgreSQLTableDDL.identityDefaults([column], table: "app.idref") == [
            #"ALTER TABLE app.idref ALTER COLUMN "other" SET DEFAULT nextval('app.idref_id_seq'::regclass);"#
        ])
        let columns = PostgreSQLSchemaQueries.tableDDLColumnsQuery(schema: "app", table: "idref", capabilities: Self.modern)
        #expect(columns.contains("AND NOT \(PostgreSQLSchemaQueries.readsOwnIdentitySequence)"))
        #expect(PostgreSQLSchemaQueries.readsOwnIdentitySequence.contains("di.refobjid = a.attrelid"))
        let legacy = PostgreSQLSchemaQueries.tableDDLColumnsQuery(
            schema: "app", table: "idref", capabilities: PostgreSQLCapabilities(serverVersion: 90_600)
        )
        #expect(!legacy.contains("pg_depend dd"))
    }

    @Test("A table with no parents lists every column, whatever the inheritance columns say")
    func plainTableListsEveryColumn() throws {
        let columns = try [["a integer", "r", "a", "f", "1", "t"], ["b integer"]]
            .map { try #require(PostgreSQLTableDDL.Column(row: $0)) }
        let written = PostgreSQLTableDDL.columnDefinitions(
            columns, table: "app.t", shape: PostgreSQLTableDDL.Shape(), capabilities: Self.modern
        )
        #expect(written.definitions == ["a integer", "b integer"])
        #expect(written.afterCreate.isEmpty)
    }

    @Test("Statements after the CREATE run before the partitions it creates")
    func afterCreateRunsBeforePartitions() throws {
        let shape = PostgreSQLTableDDL.shape(from: ["p", "RANGE (id)", nil, nil])
        let partitions = [["public.e1", "public.e", "DEFAULT", nil, "p"]].compactMap { PostgreSQLTableDDL.partition(from: $0) }
        let ddl = PostgreSQLTableDDL.script(
            name: "public.e", definitions: ["id integer NOT NULL"], shape: shape, partitions: partitions,
            afterCreate: ["ALTER TABLE public.e ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (\n  SEQUENCE NAME public.e_id_seq\n);"]
        )
        let identity = try #require(ddl.range(of: "ADD GENERATED"))
        let partition = try #require(ddl.range(of: "PARTITION OF"))
        #expect(identity.lowerBound < partition.lowerBound)
    }

    @Test("The parents read lists inheritance children only, each parent in INHERITS order")
    func parentsQuery() {
        let modern = PostgreSQLTableDDL.parentsQuery(schema: "o'rders", capabilities: Self.modern)
        #expect(modern.contains("AND NOT c.relispartition"))
        #expect(modern.contains("ORDER BY c.relname, i.inhseqno"))
        #expect(modern.contains("'o''rders'"))
        #expect(PostgreSQLCatalogQualificationTests.unqualifiedCalls(in: modern).isEmpty)
        #expect(!PostgreSQLTableDDL.parentsQuery(schema: "s", capabilities: PostgreSQLCapabilities(serverVersion: 90_600))
            .contains("relispartition"))
    }

    @Test("An index over a partitioned table is written so the server builds it on every partition")
    func indexCoversPartitions() {
        #expect(PostgreSQLTableDDL.indexCoveringPartitions(
            "CREATE INDEX events_created_idx ON ONLY public.events USING btree (created_at)"
        ) == "CREATE INDEX events_created_idx ON public.events USING btree (created_at)")
        #expect(PostgreSQLTableDDL.indexCoveringPartitions(
            "CREATE UNIQUE INDEX \"Events Key\" ON ONLY public.events USING btree (id, created_at)"
        ) == "CREATE UNIQUE INDEX \"Events Key\" ON public.events USING btree (id, created_at)")
    }

    @Test("Only the ONLY the server wrote is removed")
    func indexNamesAreNotRewritten() {
        let plain = "CREATE INDEX orders_idx ON public.orders USING btree (id)"
        #expect(PostgreSQLTableDDL.indexCoveringPartitions(plain) == plain)

        let named = "CREATE INDEX \"i ON ONLY x\" ON public.orders USING btree (id)"
        #expect(PostgreSQLTableDDL.indexCoveringPartitions(named) == named)

        let quoted = "CREATE INDEX \"a\"\"b ON ONLY c\" ON ONLY public.events USING btree (id)"
        #expect(PostgreSQLTableDDL.indexCoveringPartitions(quoted)
            == "CREATE INDEX \"a\"\"b ON ONLY c\" ON public.events USING btree (id)")

        let predicate = "CREATE INDEX i ON public.orders USING btree (id) WHERE (note = ' ON ONLY ')"
        #expect(PostgreSQLTableDDL.indexCoveringPartitions(predicate) == predicate)
    }
}
