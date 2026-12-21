@testable import TableProOracleCore
import Testing

struct OracleSessionSchemaTests {
    @Test(
        "A statement that can move the current schema is read for it",
        arguments: [
            "ALTER SESSION SET CURRENT_SCHEMA = \"AUD\"",
            "  alter /* back */ session set current_schema = aud",
            "-- restore\nALTER SESSION SET CURRENT_SCHEMA = AUD",
            "BEGIN EXECUTE IMMEDIATE 'ALTER SESSION SET CURRENT_SCHEMA = AUD'; END;",
            "DECLARE x NUMBER; BEGIN NULL; END;",
            "<<outer>> BEGIN NULL; END;",
            "CALL set_schema('AUD')",
            "WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual",
        ]
    )
    func movers(sql: String) {
        #expect(OracleSessionSchema.mayMove(after: sql))
    }

    @Test(
        "A statement this does not know is read for it too",
        arguments: ["(SELECT 1 FROM dual)", "EXEC p", "", "ALTER", "/* \(String(repeating: "x", count: 5_000)) */ SELECT 1 FROM dual"]
    )
    func unknownStatements(sql: String) {
        #expect(OracleSessionSchema.mayMove(after: sql))
    }

    @Test("A word the scan limit cuts in two is not taken for a shorter one", arguments: 4_080...4_096)
    func wordAtTheScanLimit(blanks: Int) {
        let gap = String(repeating: " ", count: blanks)
        #expect(OracleSessionSchema.mayMove(after: "ALTER\(gap)SESSION SET CURRENT_SCHEMA = AUD"))
        #expect(OracleSessionSchema.mayMove(after: "WITH\(gap)FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual"))
    }

    @Test(
        "Queries, writes and DDL cost no extra read",
        arguments: [
            "SELECT * FROM orders",
            "WITH session AS (SELECT 1 FROM dual) SELECT * FROM session",
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 1",
            "MERGE INTO t USING s ON (t.id = s.id) WHEN MATCHED THEN UPDATE SET t.a = s.a",
            "ALTER TABLE session ADD c NUMBER",
            "ALTER SYSTEM FLUSH SHARED_POOL",
            "CREATE TABLE t (a NUMBER)",
            "COMMIT",
        ]
    )
    func others(sql: String) {
        #expect(!OracleSessionSchema.mayMove(after: sql))
    }
}
