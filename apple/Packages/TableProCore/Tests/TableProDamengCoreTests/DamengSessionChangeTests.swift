import TableProDamengCore
import TableProSQLGrammar
import Testing

struct DamengSessionChangeTests {
    private static func possible(_ script: String, backslashEscapes: Bool? = false) -> DamengSessionChange {
        DamengSessionChange.possible(
            after: script, backslashEscapes: backslashEscapes, typeNames: ["VARCHAR", "DECIMAL", "INT"]
        )
    }

    @Test("A statement that names the schema, the session or a user may move the schema", arguments: [
        "SET SCHEMA \"AUD\"",
        "/* a note */ set schema aud",
        "ALTER SESSION SET CURRENT_SCHEMA = AUD",
        "CREATE SCHEMA AUD",
        "DROP SCHEMA AUD CASCADE",
        "DROP USER AUD CASCADE",
        "SELECT 1 FROM DUAL; SET SCHEMA AUD; SELECT 2 FROM DUAL",
    ])
    func namedChangeMovesTheSchema(sql: String) {
        #expect(Self.possible(sql) == .schema)
    }

    // Each of these moved the schema on DM8 V8 with EXECUTE IMMEDIATE 'SET SCHEMA AUD' in the code it runs.
    @Test("Code the text only starts may change anything in the session", arguments: [
        "BEGIN EXECUTE IMMEDIATE 'SET SCHEMA AUD'; END;",
        "DECLARE V INT; BEGIN P(V); END;",
        "CALL P",
        "EXEC P",
        "P",
        "P()",
        "\"AUD\".\"P\"",
        "SELECT F() FROM DUAL",
        "SELECT PKG.F(A) FROM T",
        "INSERT INTO T VALUES (F())",
        "INSERT INTO T (A) SELECT F(A) FROM U",
        "UPDATE T SET A = F(A)",
        "DELETE FROM T WHERE A = F(1)",
        "CREATE TABLE T AS SELECT F(A) A FROM U",
        "WITH FUNCTION F RETURN INT AS BEGIN EXECUTE IMMEDIATE 'SET SCHEMA AUD'; RETURN 1; END; SELECT F FROM DUAL",
        "SELECT 1 FROM DUAL; CALL P",
    ])
    func unseenCodeMayChangeAnything(sql: String) {
        #expect(Self.possible(sql) == [.schema, .textEscaping])
    }

    @Test("A read, a row write and a table definition leave the session alone", arguments: [
        "SELECT UPPER(A), COUNT(*) FROM T WHERE B IN (1, 2) GROUP BY UPPER(A)",
        "INSERT INTO \"S\".\"T\" (\"A\", \"USER\") VALUES (1, 'SET SCHEMA AUD')",
        "INSERT INTO T (A, B) VALUES (TO_DATE('2024-01-01', 'YYYY-MM-DD'), HEXTORAW('AB')), (NULL, NULL)",
        "UPDATE T SET A = 'CALL P()' WHERE B = 2",
        "DELETE FROM T WHERE A = 1",
        "CREATE TABLE T (A VARCHAR(10), B DECIMAL(10, 2), C INT)",
        "CREATE INDEX I ON T (A)",
        "ALTER TABLE T ADD (C INT)",
        "COMMENT ON TABLE T IS 'the SCHEMA of the SESSION'",
        "SET IDENTITY_INSERT T ON",
        "COMMIT",
    ], [true, false, nil])
    func plainStatementsChangeNothing(sql: String, backslashEscapes: Bool?) {
        #expect(Self.possible(sql, backslashEscapes: backslashEscapes).isEmpty)
    }

    @Test("A statement naming BACKSLASH_ESCAPE may change how literals read")
    func namedSettingChangesEscaping() {
        #expect(Self.possible("ALTER SESSION SET 'backslash_escape' = 1") == [.schema, .textEscaping])
        #expect(Self.possible("SELECT SF_SET_SESSION_PARA_VALUE('BACKSLASH_ESCAPE', 1)").contains(.textEscaping))
        #expect(Self.possible("SELECT PARA_VALUE FROM V$DM_INI WHERE PARA_NAME = 'BACKSLASH_ESCAPE'") == .textEscaping)
    }

    @Test("A call hidden from one reading of the backslash is still found")
    func everyReadingCounts() {
        #expect(Self.possible("SELECT '\\' || F() || '' FROM DUAL", backslashEscapes: nil) == [.schema, .textEscaping])
    }

    // Measured on DM8: MOVEB runs SET SCHEMA, TRG on T calls it, V selects it, GP keeps its rows for the session.
    private static let catalog = SQLSessionCodeCatalog(rows: [
        ["F", "MOVEB"], ["T", "T"], ["V", "V"], ["G", "GP"], ["U", "L3B"], ["S", "L3A"],
    ])

    @Test("The catalog finds code a script reaches in any of its statements, which the text alone cannot", arguments: [
        "SELECT A FROM T WHERE B < MOVEB",
        "UPDATE T SET A = MOVEB",
        "SELECT 1 FROM DUAL; INSERT INTO T VALUES (1)",
        "SELECT * FROM V",
        "SELECT * FROM L3B.T",
    ])
    func catalogFindsCode(sql: String) {
        #expect(DamengSessionChange.reach(of: sql, in: Self.catalog, backslashEscapes: false).runsCode)
    }

    @Test("A read of a triggered table and a name inside a literal run nothing")
    func catalogFindsNothing() {
        let reach = DamengSessionChange.reach(
            of: "SELECT A, 'MOVEB' FROM T; SELECT * FROM GP", in: Self.catalog, backslashEscapes: false
        )
        #expect(reach == .none)
    }

    @Test("A write naming a session temporary table may leave rows only this session has")
    func sessionRows() {
        let reach = DamengSessionChange.reach(of: "INSERT INTO GP VALUES (1)", in: Self.catalog, backslashEscapes: nil)
        #expect(reach.writesSessionRows)
    }

    @Test("A query whose code may fill a session temporary table holds rows, before DDL in the script and after it",
          arguments: [
              ("SELECT MOVEB FROM DUAL", true),
              ("SELECT * FROM V", true),
              ("SELECT L3B.FILL_GP(1) FROM DUAL", true),
              ("CREATE TABLE X (ID INT); SELECT MOVEB FROM DUAL", true),
              ("CREATE TABLE X (ID INT); SELECT L3B.FILL_GP(1) FROM DUAL", true),
              ("CREATE OR REPLACE VIEW W AS SELECT MOVEB M FROM DUAL;\n/\nSELECT * FROM W", true),
              ("SELECT L3B.FILL_GP FROM DUAL", true),
              ("SELECT * FROM L3B.T", true),
              ("CREATE TABLE X (ID INT); SELECT * FROM T", false),
              ("SELECT * FROM T", false),
          ])
    func readsFillingRows(sql: String, writes: Bool) {
        #expect(DamengSessionChange.reach(of: sql, in: Self.catalog, backslashEscapes: false).writesSessionRows == writes)
    }

    @Test("A statement after DDL in the same script is read against what the DDL may have made")
    func scriptAfterDDL() {
        let empty = SQLSessionCodeCatalog(rows: [["S", "L3A"]])
        let created = DamengSessionChange.reach(
            of: "CREATE GLOBAL TEMPORARY TABLE GP2 (ID INT) ON COMMIT PRESERVE ROWS; INSERT INTO GP2 VALUES (1)",
            in: empty,
            backslashEscapes: false
        )
        let function = DamengSessionChange.reach(
            of: "CREATE OR REPLACE FUNCTION MOVEC RETURN INT AS BEGIN RETURN 1; END;\n/\nSELECT MOVEC FROM DUAL",
            in: empty,
            backslashEscapes: false
        )
        let reads = DamengSessionChange.reach(
            of: "SELECT 1 FROM DUAL; SELECT 2 FROM DUAL", in: empty, backslashEscapes: false
        )

        #expect(created == SQLCodeReach(runsCode: true, writesSessionRows: true))
        #expect(function.runsCode)
        #expect(reads == .none)
    }

    @Test("A script of session commands and transaction control needs no catalog", arguments: [
        ("COMMIT", false),
        ("SET SCHEMA L3B; ROLLBACK", false),
        ("ALTER SESSION SET CURRENT_SCHEMA = L3B", false),
        ("COMMIT; SELECT 1 FROM DUAL", true),
    ])
    func catalogNeed(sql: String, needs: Bool) {
        #expect(DamengSessionChange.needsCatalog(for: sql, backslashEscapes: false) == needs)
    }

    @Test("A catalog that could not be read counts the script as running code")
    func unreadCatalog() {
        #expect(DamengSessionChange.reach(of: "SELECT 1", in: nil, backslashEscapes: false).runsCode)
    }

    @Test("DDL, a block and a call may change the catalog; reads, writes and SET do not", arguments: [
        ("CREATE OR REPLACE FUNCTION F RETURN INT AS BEGIN RETURN 1; END;", true),
        ("SELECT 1 FROM DUAL; DROP TRIGGER TRG", true),
        ("BEGIN NULL; END;", true),
        ("CALL P", true),
        ("SELECT 1 FROM DUAL; UPDATE T SET A = 1", false),
        ("SET SCHEMA L3B", false),
    ])
    func catalogChanges(sql: String, changes: Bool) {
        #expect(DamengSessionChange.mayChangeCatalog(after: sql, backslashEscapes: false) == changes)
    }
}
