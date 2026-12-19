import Foundation
import Testing

@testable import TableProDamengCore

struct DamengCatalogQueriesTests {
    private static func quote(_ name: String) -> String {
        "\"\(name.replacingOccurrences(of: "\"", with: "\"\""))\""
    }

    private static func literal(_ value: String) -> String {
        "'\(value.replacingOccurrences(of: "'", with: "''"))'"
    }

    // MARK: - Binds

    @Test("Every query binds one value per placeholder", arguments: [
        DamengCatalogQueries.tables(owners: ["A", "B", "C"]),
        DamengCatalogQueries.columns(schema: "S", table: nil),
        DamengCatalogQueries.columns(schema: "S", table: "T"),
        DamengCatalogQueries.identityColumns(schema: "S", table: nil),
        DamengCatalogQueries.identityColumns(schema: "S", table: "T"),
        DamengCatalogQueries.indexes(schema: "S", table: "T"),
        DamengCatalogQueries.indexDefinitions(schema: "S", table: nil),
        DamengCatalogQueries.foreignKeys(schema: "S", table: nil),
        DamengCatalogQueries.foreignKeys(schema: "S", table: "T"),
        DamengCatalogQueries.tableConstraints(schema: "S", table: "T"),
        DamengCatalogQueries.comments(schema: "S", table: "T"),
        DamengCatalogQueries.viewDDL(schema: "S", view: "V"),
        DamengCatalogQueries.viewText(schema: "S", view: "V"),
        DamengCatalogQueries.routineSource(schema: "S", name: "P", isFunction: false),
        DamengCatalogQueries.objects(schema: "S", types: ["PACKAGE", "PACKAGE BODY"], name: "P"),
        DamengCatalogQueries.packageSource(schema: "S", name: "P"),
        DamengCatalogQueries.synonyms(schema: "S", name: "Y"),
        DamengCatalogQueries.triggers(schema: "S", table: nil),
        DamengCatalogQueries.triggers(schema: "S", table: "T"),
        DamengCatalogQueries.oracleShapeTriggers(schema: "S", table: "T"),
        DamengCatalogQueries.sequences(schema: "S", name: "Q"),
        DamengCatalogQueries.partitions(schema: "S", table: "T"),
        DamengCatalogQueries.subpartitions(schema: "S", table: "T"),
        DamengCatalogQueries.tableMetadata(schema: "S", table: nil),
        DamengCatalogQueries.tableSizes(schema: "S", table: "T"),
        DamengCatalogQueries.exactRowCount(schema: "S", table: "T")
    ])
    func bindCount(_ query: DamengCatalogQuery) {
        #expect(query.sql.filter { $0 == "?" }.count == query.parameters.count)
    }

    @Test("A name reaches the server as a bind, never as text")
    func namesAreBound() {
        let query = DamengCatalogQueries.columns(schema: "S'X", table: "T\"Y")
        #expect(!query.sql.contains("S'X"))
        #expect(!query.sql.contains("T\"Y"))
        #expect(query.parameters == ["S'X", "T\"Y", "S'X", "T\"Y"])
    }

    @Test("Subpartitions bind the table, then the schema, then the schema the other tables are not in")
    func subpartitionBindOrder() {
        #expect(DamengCatalogQueries.subpartitions(schema: "S", table: "T").parameters == ["T", "S", "S"])
    }

    @Test("GET_DDL takes the name before the schema")
    func viewDDLBindOrder() {
        #expect(DamengCatalogQueries.viewDDL(schema: "S", view: "V").parameters == ["V", "S"])
    }

    // MARK: - Tables and columns

    @Test("A partitioned table lists with its partition count")
    func partitionedTable() {
        let row = DamengCatalogQueries.tableRow(["AUDIT_SCAT_PR", "TABLE", "S", nil, "YES", "3"])
        #expect(row == DamengTableRow(name: "AUDIT_SCAT_PR", type: "PARTITIONED TABLE", schema: "S", comment: nil, partitionCount: 3))
    }

    @Test("A view and a plain table carry no partition count")
    func viewAndTable() {
        let view = DamengCatalogQueries.tableRow(["V", "VIEW", "S", "view comment", "NO", nil])
        let table = DamengCatalogQueries.tableRow(["T", "TABLE", "S", "  ", "NO", nil])
        #expect(view == DamengTableRow(name: "V", type: "VIEW", schema: "S", comment: "view comment", partitionCount: nil))
        #expect(table == DamengTableRow(name: "T", type: "TABLE", schema: "S", comment: nil, partitionCount: nil))
    }

    @Test("A column row reads the spelled type, nullability, key and default")
    func columnRow() {
        let row = DamengCatalogQueries.columnRow([
            "AUDIT_SCAT_R1", "Code", "VARCHAR", "80", nil, "7", "20", "N", nil, "code's", "N"
        ])
        #expect(row == DamengColumnRow(
            table: "AUDIT_SCAT_R1", name: "Code", dataType: "VARCHAR(20 CHAR)",
            isNullable: false, isPrimaryKey: false, defaultValue: nil, comment: "code's"
        ))
        let key = DamengCatalogQueries.columnRow(["T", "d", "DEC", "22", "8", "0", "0", "Y", "(-5)", nil, "Y"])
        #expect(key?.dataType == "DEC(8,0)")
        #expect(key?.isNullable == true)
        #expect(key?.isPrimaryKey == true)
        #expect(key?.defaultValue == "(-5)")
    }

    @Test("An identity reads only as two whole numbers")
    func identityRow() {
        let identity = DamengCatalogQueries.identityRow(["T", "Id", "5", "2"])
        #expect(identity == DamengIdentityRow(table: "T", column: "Id", identity: DamengIdentity(seed: "5", increment: "2")))
        let unreadable = DamengCatalogQueries.identityRow(["T", "Id", "5); DROP", "2"])
        #expect(unreadable == DamengIdentityRow(table: "T", column: "Id", identity: nil))
    }

    // MARK: - Indexes

    @Test("Index rows group their columns in key order")
    func indexRows() {
        let rows: [[String?]] = [
            ["T", "IX_A", "NONUNIQUE", "a", "N"],
            ["T", "IX_A", "NONUNIQUE", "b", "N"],
            ["T", "PK_T", "UNIQUE", "Id", "Y"],
            ["U", "IX_A", "UNIQUE", "x", "N"]
        ]
        #expect(DamengCatalogQueries.indexRows(rows) == [
            DamengIndexRow(table: "T", name: "IX_A", isUnique: false, isPrimary: false, columns: ["a", "b"]),
            DamengIndexRow(table: "T", name: "PK_T", isUnique: true, isPrimary: true, columns: ["Id"]),
            DamengIndexRow(table: "U", name: "IX_A", isUnique: true, isPrimary: false, columns: ["x"])
        ])
    }

    @Test("An index row renders from INDEXDEF's key list, without its STORAGE clause")
    func indexDefinitionRow() throws {
        let rows: [[String?]] = [
            ["T", "IX_AB", "NONUNIQUE", "A", "ASC", "NORMAL", "N",
             #"CREATE  INDEX "IX_AB" ON "S"."T"("A" ASC,"B" DESC) STORAGE(ON "MAIN", CLUSTERBTR) ;"#],
            ["T", "IX_AB", "NONUNIQUE", "B", "DESC", "NORMAL", "N",
             #"CREATE  INDEX "IX_AB" ON "S"."T"("A" ASC,"B" DESC) STORAGE(ON "MAIN", CLUSTERBTR) ;"#],
            ["T", "IX_F", "NONUNIQUE", "B", "DESC", "FUNCTION-BASED NORMAL", "N",
             #"CREATE  INDEX "IX_F" ON "S"."T"(UPPER(B)) STORAGE(ON "MAIN", CLUSTERBTR) ;"#],
            ["T", "IX_U", "UNIQUE", "B", "ASC", "NORMAL", "N", "no privilege"],
        ]
        let parsed = rows.compactMap(DamengCatalogQueries.indexDefinitionRow)
        #expect(parsed.map(\.table) == ["T", "T", "T", "T"])
        #expect(try DamengDDLIndexes.createStatements(
            rows: parsed.map(\.index), schema: "S", table: "T", quote: { "\"\($0)\"" }
        ) == [
            #"CREATE INDEX "S"."IX_AB" ON "S"."T" ("A" ASC,"B" DESC);"#,
            #"CREATE INDEX "S"."IX_F" ON "S"."T" (UPPER(B));"#,
            #"CREATE UNIQUE INDEX "S"."IX_U" ON "S"."T" ("B");"#,
        ])
        #expect(DamengCatalogQueries.indexDefinitionRow(["T", "IX", "UNIQUE", nil]) == nil)
    }

    // MARK: - Foreign keys and comments

    @Test("A foreign key row keeps its referenced schema and delete rule")
    func foreignKeyRow() {
        let row = DamengCatalogQueries.foreignKeyRow(["AUDIT_SCAT_FK", "FK1", "Pid", "AUDIT_SCAT_P", "Id", "CASCADE", "S"])
        #expect(row == DamengForeignKeyRow(
            table: "AUDIT_SCAT_FK", name: "FK1", column: "Pid", referencedTable: "AUDIT_SCAT_P",
            referencedColumn: "Id", referencedSchema: "S", onDelete: "CASCADE"
        ))
        #expect(DamengCatalogQueries.foreignKeyRow(["T", "FK1", "a", "P", "Id", nil, nil])?.onDelete == "NO ACTION")
    }

    @Test("Comments come back as COMMENT ON statements")
    func commentStatements() {
        let rows: [[String?]] = [
            [nil, "VIEW", "view comment"],
            ["Alias", nil, "alias's"],
            ["empty", nil, ""]
        ]
        let statements = DamengCatalogQueries.commentStatements(
            rows, qualifiedTable: "\"S\".\"V\"", quote: Self.quote, literal: Self.literal
        )
        #expect(statements == [
            "COMMENT ON VIEW \"S\".\"V\" IS 'view comment'",
            "COMMENT ON COLUMN \"S\".\"V\".\"Alias\" IS 'alias''s'"
        ])
    }

    // MARK: - Views and routines

    @Test("A stored CREATE becomes CREATE OR REPLACE", arguments: [
        ("CREATE VIEW \"S\".\"V\" AS SELECT 1;", "CREATE OR REPLACE VIEW \"S\".\"V\" AS SELECT 1;"),
        ("create view v3 as\nselect 1", "CREATE OR REPLACE view v3 as\nselect 1"),
        ("CREATE OR REPLACE VIEW V AS SELECT 1", "CREATE OR REPLACE VIEW V AS SELECT 1"),
        ("CREATE  OR\n REPLACE VIEW V AS SELECT 1", "CREATE  OR\n REPLACE VIEW V AS SELECT 1"),
        ("CREATE /* note */ OR REPLACE VIEW V AS SELECT 1", "CREATE /* note */ OR REPLACE VIEW V AS SELECT 1"),
        ("CREATE -- note\nOR /* x */ REPLACE VIEW V AS SELECT 1", "CREATE -- note\nOR /* x */ REPLACE VIEW V AS SELECT 1"),
        ("CREATE /* x */ VIEW V AS SELECT 1", "CREATE OR REPLACE /* x */ VIEW V AS SELECT 1"),
        ("\n  CREATE   VIEW V AS SELECT 1", "CREATE OR REPLACE VIEW V AS SELECT 1"),
        ("create   trigger T before insert on X for each row begin null; end;",
         "CREATE OR REPLACE trigger T before insert on X for each row begin null; end;")
    ])
    func replacingCreate(ddl: String, expected: String) {
        #expect(DamengCatalogQueries.replacingCreate(ddl) == expected)
    }

    @Test("A routine's single source row is its whole CREATE")
    func routineSource() {
        let rows: [[String?]] = [["CREATE OR REPLACE PROCEDURE \"S\".\"P\" AS BEGIN NULL; END;\n"]]
        #expect(DamengCatalogQueries.sourceText(rows) == "CREATE OR REPLACE PROCEDURE \"S\".\"P\" AS BEGIN NULL; END;")
        #expect(DamengCatalogQueries.sourceText([["FUNCTION F RETURN INT\n"], ["AS BEGIN RETURN 1; END;"]])
            == "CREATE OR REPLACE FUNCTION F RETURN INT\nAS BEGIN RETURN 1; END;")
        #expect(DamengCatalogQueries.sourceText([["CREATE PROCEDURE P AS BEGIN NULL; END;"]])
            == "CREATE OR REPLACE PROCEDURE P AS BEGIN NULL; END;")
        #expect(DamengCatalogQueries.sourceText([]) == nil)
    }

    @Test("A package is its specification, then its body")
    func packageDefinition() {
        let rows: [[String?]] = [
            ["PKG", "PACKAGE", "CREATE OR REPLACE PACKAGE \"S\".\"PKG\" AS PROCEDURE P; END;"],
            ["PKG", "PACKAGE BODY", "CREATE OR REPLACE PACKAGE BODY \"S\".\"PKG\" AS PROCEDURE P AS BEGIN NULL; END; END;"]
        ]
        #expect(DamengCatalogQueries.packageDefinition(rows) == """
            CREATE OR REPLACE PACKAGE "S"."PKG" AS PROCEDURE P; END;

            CREATE OR REPLACE PACKAGE BODY "S"."PKG" AS PROCEDURE P AS BEGIN NULL; END; END;
            """)
        #expect(DamengCatalogQueries.packageDefinition(Array(rows.prefix(1)))
            == "CREATE OR REPLACE PACKAGE \"S\".\"PKG\" AS PROCEDURE P; END;")
        #expect(DamengCatalogQueries.packageDefinition([]) == nil)
    }

    @Test("A synonym is written the way GET_DDL writes it")
    func synonymDefinition() throws {
        let synonym = try #require(DamengCatalogQueries.synonymRow(["AUDIT_SCAT_SYN", "S", "S", "AUDIT_SCAT_T", nil]))
        #expect(DamengCatalogQueries.synonymDefinition(synonym, quote: Self.quote)
            == "CREATE OR REPLACE SYNONYM \"S\".\"AUDIT_SCAT_SYN\" FOR \"S\".\"AUDIT_SCAT_T\"")
        let linked = try #require(DamengCatalogQueries.synonymRow(["R", "S", "O", "T", "LNK"]))
        #expect(DamengCatalogQueries.synonymDefinition(linked, quote: Self.quote)
            == "CREATE OR REPLACE SYNONYM \"S\".\"R\" FOR \"O\".\"T\"@\"LNK\"")
    }

    // MARK: - Triggers

    struct TriggerTypeCase: Sendable {
        let type: String
        let timing: String
        let orientation: String?
    }

    // TRIGGERING_TYPE values DM 8.1 returned, and an Oracle-shaped TRIGGER_TYPE.
    @Test("A trigger type splits into timing and orientation", arguments: [
        TriggerTypeCase(type: "BEFORE ROW", timing: "BEFORE", orientation: "ROW"),
        TriggerTypeCase(type: "AFTER STMT", timing: "AFTER", orientation: "STATEMENT"),
        TriggerTypeCase(type: "AFTER ROW", timing: "AFTER", orientation: "ROW"),
        TriggerTypeCase(type: "INSTEAD OF ROW", timing: "INSTEAD OF", orientation: "ROW"),
        TriggerTypeCase(type: "AFTER EVENT", timing: "AFTER", orientation: nil),
        TriggerTypeCase(type: "BEFORE EACH ROW", timing: "BEFORE", orientation: "ROW"),
        TriggerTypeCase(type: "AFTER STATEMENT", timing: "AFTER", orientation: "STATEMENT")
    ])
    func triggerType(_ testCase: TriggerTypeCase) {
        #expect(DamengCatalogQueries.timing(fromTriggerType: testCase.type) == testCase.timing)
        #expect(DamengCatalogQueries.orientation(fromTriggerType: testCase.type) == testCase.orientation)
    }

    @Test("A DM trigger row carries its whole CREATE")
    func damengTriggerRow() {
        let body = "CREATE OR REPLACE TRIGGER \"S\".\"TRG\" BEFORE INSERT ON \"S\".\"T\" FOR EACH ROW BEGIN NULL; END;"
        let row = DamengCatalogQueries.triggerRow(["TRG", "S", "T", "BEFORE ROW", "INSERT", "N", body + "\n"])
        #expect(row == DamengTriggerRow(
            name: "TRG", schema: "S", table: "T", timing: "BEFORE", orientation: "ROW",
            event: "INSERT", isEnabled: false, definition: body
        ))
    }

    @Test("A disabled trigger's CREATE takes DISABLE where its header ends", arguments: [
        ("CREATE OR REPLACE TRIGGER T BEFORE INSERT ON X FOR EACH ROW BEGIN NULL; END;",
         "CREATE OR REPLACE TRIGGER T BEFORE INSERT ON X FOR EACH ROW DISABLE BEGIN NULL; END;"),
        ("CREATE TRIGGER T BEFORE UPDATE ON X FOR EACH ROW WHEN (NEW.A > (1)) BEGIN NULL; END;",
         "CREATE TRIGGER T BEFORE UPDATE ON X FOR EACH ROW WHEN (NEW.A > (1)) DISABLE BEGIN NULL; END;"),
        ("create trigger t after insert on x declare n int; begin null; end;",
         "create trigger t after insert on x DISABLE declare n int; begin null; end;"),
        ("CREATE TRIGGER \"BEGIN\" /* WHEN */ BEFORE INSERT ON \"DECLARE\" FOR EACH ROW BEGIN NULL; END;",
         "CREATE TRIGGER \"BEGIN\" /* WHEN */ BEFORE INSERT ON \"DECLARE\" FOR EACH ROW DISABLE BEGIN NULL; END;"),
        ("CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW ENABLE BEGIN NULL; END;",
         "CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW DISABLE BEGIN NULL; END;"),
        ("CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW DISABLE /* off */ BEGIN NULL; END;",
         "CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW DISABLE /* off */ BEGIN NULL; END;")
    ])
    func disablingTrigger(ddl: String, expected: String) {
        #expect(DamengCatalogQueries.triggerWithStatus(ddl, enabled: false, backslashEscapes: nil) == expected)
    }

    @Test("An enabled trigger created with DISABLE loses it", arguments: [
        ("CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW DISABLE BEGIN NULL; END;",
         "CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW BEGIN NULL; END;"),
        ("CREATE TRIGGER T BEFORE UPDATE ON X FOR EACH ROW WHEN (NEW.A > 1) disable\n  DECLARE N INT; BEGIN NULL; END;",
         "CREATE TRIGGER T BEFORE UPDATE ON X FOR EACH ROW WHEN (NEW.A > 1) DECLARE N INT; BEGIN NULL; END;"),
        ("CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW BEGIN NULL; END;",
         "CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW BEGIN NULL; END;")
    ])
    func enablingTrigger(ddl: String, expected: String) {
        #expect(DamengCatalogQueries.triggerWithStatus(ddl, enabled: true, backslashEscapes: nil) == expected)
    }

    @Test("A backslash before a quote ends the string only where BACKSLASH_ESCAPE is off")
    func triggerStatusFollowsBackslashMode() {
        let ddl = #"CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW WHEN (NEW.A = 'O\'B') BEGIN NULL; END;"#
        let disabled = #"CREATE TRIGGER T BEFORE INSERT ON X FOR EACH ROW WHEN (NEW.A = 'O\'B') DISABLE BEGIN NULL; END;"#
        let escaping = DamengCatalogQueries.triggerWithStatus(ddl, enabled: false, backslashEscapes: true)
        let literal = DamengCatalogQueries.triggerWithStatus(ddl, enabled: false, backslashEscapes: false)
        let unknown = DamengCatalogQueries.triggerWithStatus(ddl, enabled: false, backslashEscapes: nil)
        #expect(escaping == disabled)
        #expect(literal != disabled)
        #expect(unknown == nil)
    }

    @Test("A CREATE with no body has no place for DISABLE, and needs none when enabled")
    func triggerWithoutBody() {
        let ddl = "CREATE TRIGGER T BEFORE INSERT ON X"
        #expect(DamengCatalogQueries.triggerWithStatus(ddl, enabled: false, backslashEscapes: nil) == nil)
        #expect(DamengCatalogQueries.triggerWithStatus(ddl, enabled: true, backslashEscapes: nil) == ddl)
    }

    @Test("A schema event trigger has no table")
    func schemaTriggerRow() {
        let row = DamengCatalogQueries.triggerRow(["TRG_DDL", "S", nil, "AFTER EVENT", "CREATE", "Y", "CREATE TRIGGER x"])
        #expect(row?.table == nil)
        #expect(row?.definition == "CREATE OR REPLACE TRIGGER x")
        #expect(row?.orientation == nil)
        #expect(row?.isEnabled == true)
    }

    @Test("An Oracle-shaped body gets its header from DESCRIPTION")
    func oracleTriggerRow() {
        let row = DamengCatalogQueries.triggerRow([
            "TRG", "S", "T", "BEFORE EACH ROW", "INSERT", "ENABLED", "BEGIN NULL; END;",
            "\"S\".\"TRG\" BEFORE INSERT ON \"S\".\"T\" FOR EACH ROW"
        ])
        #expect(row?.isEnabled == true)
        #expect(row?.definition == "CREATE OR REPLACE TRIGGER \"S\".\"TRG\" BEFORE INSERT ON \"S\".\"T\" FOR EACH ROW\nBEGIN NULL; END;")
        let headless = DamengCatalogQueries.triggerRow(["TRG", "S", "T", "BEFORE ROW", "INSERT", "DISABLED", "BEGIN NULL; END;"])
        #expect(headless?.definition == nil)
        #expect(headless?.isEnabled == false)
    }

    @Test("Only a missing column moves to the Oracle shape", arguments: [
        (Int32(-2_111), true), (Int32(-2_207), true), (Int32(-5_504), false), (Int32(0), false)
    ])
    func missingColumn(code: Int32, expected: Bool) {
        #expect(DamengCatalogQueries.isMissingColumn(serverCode: code) == expected)
    }

    // MARK: - Sequences

    // The ALL_SEQUENCES rows DM 8.1 returned after two NEXTVALs; both texts ran on it.
    @Test("A sequence restarts at LAST_NUMBER with its options")
    func sequenceDDL() throws {
        let cached = try #require(DamengCatalogQueries.sequenceRow([
            "AUDIT_SCAT_SEQ", "AUDIT_SCAT_S", "1", "99999", "3", "Y", "N", "5", "25"
        ]))
        #expect(DamengCatalogQueries.sequenceDDL(cached, quote: Self.quote) == """
            CREATE SEQUENCE "AUDIT_SCAT_S"."AUDIT_SCAT_SEQ"
                INCREMENT BY 3
                START WITH 25
                MAXVALUE 99999
                MINVALUE 1
                CYCLE
                CACHE 5
                NOORDER
            """)
        let uncached = try #require(DamengCatalogQueries.sequenceRow([
            "AUDIT_SCAT_SEQ2", "AUDIT_SCAT_S", "1", "9223372036854775807", "1", "N", "N", "0", "3"
        ]))
        #expect(DamengCatalogQueries.sequenceDDL(uncached, quote: Self.quote) == """
            CREATE SEQUENCE "AUDIT_SCAT_S"."AUDIT_SCAT_SEQ2"
                INCREMENT BY 1
                START WITH 3
                MAXVALUE 9223372036854775807
                MINVALUE 1
                NOCYCLE
                NOCACHE
                NOORDER
            """)
    }

    @Test("A sequence value that is not a number never reaches the text")
    func sequenceRejectsText() throws {
        let row = try #require(DamengCatalogQueries.sequenceRow(["Q", "S", "1; DROP", "10", "1", "N", "Y", "x", "1"]))
        let ddl = DamengCatalogQueries.sequenceDDL(row, quote: Self.quote)
        #expect(!ddl.contains("DROP"))
        #expect(ddl.contains("    NOCACHE"))
        #expect(ddl.hasSuffix("    ORDER"))
    }

    // MARK: - Partitions

    struct BoundCase: Sendable {
        let highValue: String
        let partitioning: String
        let bound: String
    }

    // HIGH_VALUE and partitioning types as DM 8.1 returned them.
    @Test("A partition bound is spelled per partitioning type", arguments: [
        BoundCase(highValue: "10", partitioning: "RANGE", bound: "VALUES LESS THAN (10)"),
        BoundCase(highValue: "MAXVALUE", partitioning: "RANGE", bound: "VALUES LESS THAN (MAXVALUE)"),
        BoundCase(highValue: "'a','b'", partitioning: "LIST", bound: "VALUES ('a','b')"),
        BoundCase(highValue: "DEFAULT", partitioning: "LIST", bound: "VALUES (DEFAULT)")
    ])
    func partitionBound(_ testCase: BoundCase) {
        let bound = DamengCatalogQueries.partitionBound(highValue: testCase.highValue, partitioning: testCase.partitioning)
        #expect(bound == testCase.bound)
    }

    @Test("A hash partition has no bound")
    func hashPartition() {
        #expect(DamengCatalogQueries.partitionBound(highValue: nil, partitioning: "HASH") == nil)
        #expect(DamengCatalogQueries.partitionBound(highValue: "", partitioning: "RANGE") == nil)
    }

    @Test("A partition of a composite table says so")
    func compositePartition() {
        let composite = DamengCatalogQueries.partitionRow(["c1", "1", nil, "100", "RANGE", "HASH"])
        let single = DamengCatalogQueries.partitionRow(["p1", "1", "12", "10", "RANGE", "NONE"])
        #expect(composite == DamengPartitionRow(
            name: "c1", position: 1, rowCount: nil, bound: "VALUES LESS THAN (100)", isComposite: true
        ))
        #expect(single?.isComposite == false)
        #expect(single?.rowCount == 12)
        #expect(DamengCatalogQueries.subpartitionRow(["c1", "DMHASHPART0", "1"])
            == DamengSubpartitionRow(parent: "c1", name: "DMHASHPART0", position: 1))
    }

    // MARK: - Size

    @Test("A table with no secondary index has zero index bytes")
    func tableSizeRow() {
        #expect(DamengCatalogQueries.tableSizeRow(["T", "400000", "16777216", nil])
            == DamengTableSizeRow(table: "T", rowCount: 400_000, totalBytes: 16_777_216, indexBytes: 0))
        #expect(DamengCatalogQueries.tableSizeRow(["T", "3", "49152", "16384"])?.indexBytes == 16_384)
    }

    @Test("The listing carries the escaped schema as text")
    func allTablesListing() {
        let sql = DamengCatalogQueries.allTablesListing(escapedSchema: "O''NEIL")
        #expect(sql.contains("WHERE t.OWNER = 'O''NEIL' AND t.TEMPORARY = 'N'"))
        #expect(!sql.contains("?"))
    }

    @Test("An empty list still binds one placeholder")
    func emptyPlaceholders() {
        #expect(DamengCatalogQueries.placeholders(0) == "?")
        #expect(DamengCatalogQueries.placeholders(3) == "?, ?, ?")
    }
}
