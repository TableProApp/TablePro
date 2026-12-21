import TableProDamengCore
import Testing

// F, PKG.F and SYSDBA.F stand for functions that run SET SCHEMA; each form here moved the schema on DM8 V8.
struct DamengBareNameCallsTests {
    private static let typeNames: Set<String> = ["VARCHAR", "DECIMAL", "INT", "DATE", "TIMESTAMP"]

    private static func change(_ sql: String) -> DamengSessionChange {
        DamengSessionChange.possible(after: sql, backslashEscapes: false, typeNames: typeNames)
    }

    private static func replays(_ sql: String) -> Bool {
        DamengStatementClassifier.isSafeToReplay(sql, backslashEscapes: false, typeNames: typeNames)
    }

    @Test("A bare name no table could hold as a column counts as a call", arguments: [
        "SELECT F FROM DUAL",
        "SELECT F",
        "select f from dual",
        "SELECT \"F\" FROM DUAL",
        "SELECT \"END\" FROM DUAL",
        "SELECT F X FROM DUAL D",
        "SELECT D.F FROM DUAL D",
        "SELECT SYSDBA.F FROM DUAL",
        "SELECT F LIMIT 1",
        "SELECT TOP 1 F FROM DUAL",
        "SELECT 1 FROM DUAL WHERE F = 1",
        "SELECT 1 F FROM DUAL UNION ALL SELECT F FROM DUAL",
        "SELECT CASE WHEN F = 1 THEN SYSDATE END FROM DUAL",
        "SELECT A, (SELECT B FROM (SELECT F B FROM DUAL) X) FROM T",
        "SELECT X.A FROM (SELECT A FROM T) X WHERE F = 1",
        "SELECT '\"' || F || '\"' FROM DUAL",
        "SELECT 名前 FROM DUAL",
        "SELECT D.*, F FROM DUAL D",
    ])
    func nameWithoutATableIsACall(sql: String) {
        #expect(!Self.replays(sql))
        #expect(Self.change(sql) == [.schema, .textEscaping])
    }

    @Test("A row of VALUES sees no table, so a bare name in it is a call", arguments: [
        "INSERT INTO T VALUES (F, 1)",
        "INSERT INTO T (A, B) VALUES (1, 'x'), (2, SYSDBA.F)",
        "INSERT INTO T (A) SELECT F FROM DUAL",
        "WITH C AS (SELECT F A FROM DUAL) SELECT A FROM C",
        "CREATE TABLE T AS SELECT F A FROM DUAL",
    ])
    func insertedNameIsACall(sql: String) {
        #expect(Self.change(sql) == [.schema, .textEscaping])
    }

    @Test("An ordinary read keeps its replay and its one round trip", arguments: [
        "SELECT A, B FROM T",
        "SELECT * FROM \"S\".\"T\" WHERE \"a b\" = 'F' ORDER BY \"ID\" OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY",
        "SELECT T.A, U.B FROM T JOIN U ON U.ID = T.ID WHERE T.C IS NOT NULL",
        "SELECT A FROM S.T WHERE EXISTS (SELECT 1 FROM U WHERE U.ID = T.ID AND U.B > C)",
        "SELECT A, COUNT(*) N FROM T GROUP BY A HAVING COUNT(*) > 1 ORDER BY N DESC NULLS LAST",
        "SELECT X.A, CASE WHEN X.A > 1 THEN 'a' ELSE 'b' END FROM (SELECT A FROM T) X ORDER BY X.A LIMIT 10 OFFSET 5",
        "SELECT * FROM (SELECT T.*, ROW_NUMBER() OVER (PARTITION BY B ORDER BY A) RN FROM T) X WHERE X.RN < 5 AND X.A = 1",
        "SELECT SUM(A) OVER (ORDER BY B ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) FROM T",
        "SELECT A FROM T UNION ALL SELECT B FROM U ORDER BY A",
        "SELECT COUNT(*) FROM (SELECT A FROM T WHERE ROWNUM <= 10) X",
        "SELECT A FROM DUAL, T",
        "SELECT F FROM T",
    ])
    func ordinaryReadIsLeftAlone(sql: String) {
        #expect(Self.replays(sql))
        #expect(Self.change(sql).isEmpty)
    }

    @Test("A word DM8 answers itself, a typed literal and a sequence are no calls", arguments: [
        "SELECT 1 FROM DUAL",
        "SELECT SYSDATE, USER, CURRENT_TIMESTAMP FROM DUAL",
        "SELECT DUMMY FROM DUAL",
        "SELECT CASE WHEN 1 = 1 THEN 'F' END FROM DUAL",
        "SELECT DATE '2024-01-01' + INTERVAL '1' DAY FROM DUAL",
        "SELECT LEVEL FROM DUAL CONNECT BY LEVEL <= 10",
    ])
    func builtInWordIsNoCall(sql: String) {
        #expect(Self.replays(sql))
        #expect(Self.change(sql).isEmpty)
    }

    @Test("A written row of plain values costs no second round trip", arguments: [
        "INSERT INTO T VALUES (1, 'F', NULL, DEFAULT, ?)",
        "INSERT INTO T (F, B) VALUES (SYSDATE, TIMESTAMP '2024-01-01 00:00:00'), (DATE '2024-01-01', -1.5E3)",
        "INSERT INTO T (A) SELECT B FROM U",
        "INSERT INTO T (A) (SELECT B FROM U)",
        "UPDATE T SET A = B WHERE C = 1",
        "UPDATE T SET A = (SELECT B FROM U WHERE U.ID = T.ID) WHERE C = 1",
        "MERGE INTO T USING (SELECT ? AS ID FROM DUAL) S ON (T.ID = S.ID) WHEN MATCHED THEN UPDATE SET A = 1",
        "WITH C AS (SELECT A FROM T) SELECT A FROM C",
        "CREATE VIEW V AS SELECT A FROM T",
        "GRANT SELECT ON T TO U",
        "EXPLAIN SELECT F FROM DUAL",
    ])
    func plainWriteIsLeftAlone(sql: String) {
        #expect(Self.change(sql).isEmpty)
    }
}
