import Foundation
import TableProSQLGrammar
import Testing

struct SQLExplainStatementTests {
    private static let postgreSQL = SQLLexicalReadings.resolve(databaseTypeId: "PostgreSQL", declared: nil, session: nil)
        .execution

    private func read(_ sql: String) -> SQLExplainStatement.Reading? {
        SQLExplainStatement.read(sql, grammar: Self.postgreSQL)?.reading
    }

    private func explained(_ sql: String) -> (statement: String, runs: Bool)? {
        guard case .explains(let start, let runs) = read(sql) else { return nil }
        return ((sql as NSString).substring(from: start), runs)
    }

    @Test("A parenthesised statement is the statement, not an option list")
    func parenthesisedStatement() {
        let sql = "EXPLAIN ANALYZE (WITH g AS (DELETE FROM t RETURNING *) SELECT 1)"
        #expect(explained(sql)?.statement == "(WITH g AS (DELETE FROM t RETURNING *) SELECT 1)")
        #expect(explained(sql)?.runs == true)
    }

    @Test("A quoted, unknown or ANALYZE option may run the statement", arguments: [
        "EXPLAIN (\"analyze\") DELETE FROM t",
        "EXPLAIN (VERBOSE, U&\"analyze\") DELETE FROM t",
        "EXPLAIN (ANALYSE) DELETE FROM t",
        "EXPLAIN frobnicate DELETE FROM t",
        "DESC ANALYZE DELETE FROM t",
        "ANALYZE SELECT 1",
        "EXPLAIN (\"analyze\") TABLE t ORDER BY concat(f(), xmlelement(name function))",
    ])
    func optionThatMayRun(sql: String) {
        #expect(explained(sql)?.runs == true)
    }

    // DuckDB 2.0 runs the statement under `ANALYZE FALSE`: what it reads is the option, not its value.
    @Test("ANALYZE with any value, or anywhere in the text, may run the statement", arguments: [
        "EXPLAIN (ANALYZE FALSE) DELETE FROM t",
        "EXPLAIN (analyze off, FORMAT JSON) DELETE FROM t",
        "EXPLAIN (ANALYZE 0) DELETE FROM t",
        "EXPLAIN (ANALYZE TRUE) DELETE FROM t",
        "EXPLAIN (ANALYZE OFF, ANALYZE) DELETE FROM t",
        "EXPLAIN (ANALYZE OFFSET) DELETE FROM t",
        "EXPLAIN (ANALYZE 01) DELETE FROM t",
        "EXPLAIN (ANALYZE 'off') DELETE FROM t",
        "EXPLAIN (ANALYZE FALSE) DROP PERSISTENT SECRET warehouse",
    ])
    func analyzeWithAnyValueRuns(sql: String) {
        #expect(explained(sql)?.runs == true)
    }

    @Test("A planning option leaves the statement unrun, and its comments stay with it", arguments: [
        ("EXPLAIN (FORMAT \"json\", VERBOSE) DELETE FROM t", "DELETE FROM t"),
        ("EXPLAIN FORMAT /* x */ = JSON /* plan */ SELECT 1", "/* plan */ SELECT 1"),
        ("EXPLAIN QUERY PLAN -- note\nSELECT 1", "-- note\nSELECT 1"),
        ("EXPLAIN PLAN header = 1, actions = 1 SELECT 1", "SELECT 1"),
    ])
    func planningOption(sql: String, statement: String) {
        #expect(explained(sql)?.statement == statement)
        #expect(explained(sql)?.runs == false)
    }

    @Test("The keyword of a statement of its own is not an option, so no later word is the statement", arguments: [
        "EXPLAIN ANALYZE SET log_query_path = values.\"/tmp/out\"",
        "EXPLAIN (ANALYZE) SET threads = values.\"2\"",
        "EXPLAIN ANALYZE SET VARIABLE v = (SELECT 42)",
        "EXPLAIN ANALYZE PREPARE p AS SELECT 1",
        "EXPLAIN ANALYZE PRAGMA threads = values.\"2\"",
        "EXPLAIN ANALYZE LOAD values",
        "EXPLAIN SET threads = values.\"2\"",
        "EXPLAIN FORMAT JSON SET threads = values.\"2\"",
    ])
    func statementKeywordIsNotAnOption(sql: String) {
        #expect(read(sql) == .unreadable)
    }

    @Test("A statement's keyword before = is a setting, and SET after PLAN names the plan", arguments: [
        ("EXPLAIN PLAN SET STATEMENT_ID = 'TP1' INTO plan_table FOR SELECT 1 FROM dual", "SELECT 1 FROM dual"),
        ("EXPLAIN PLAN SET STATEMENT_NAME = 'TP1' FOR SELECT 1 FROM dummy", "SELECT 1 FROM dummy"),
        ("EXPLAIN AST optimize = 1 SELECT 1", "SELECT 1"),
    ])
    func statementKeywordThatNamesAnOption(sql: String, statement: String) {
        #expect(explained(sql)?.statement == statement)
    }

    @Test("A name alone is described, and a text with no statement is unreadable")
    func describedAndUnreadable() {
        #expect(read("DESC orders") == .describesObject)
        #expect(read("ANALYZE TABLE orders") == .describesObject)
        #expect(read("DESC FUNCTION f(NUMBER)") == .describesObject)
        #expect(read("DESCRIBE PROCEDURE s.p(VARCHAR, NUMBER(38, 0))") == .describesObject)
        #expect(read("EXPLAIN (\"analyze\") RESET VARIABLE function") == .unreadable)
        #expect(read("DESCRIBE FROM t function JOIN f(1) ON 1") == .unreadable)
        #expect(read("EXPLAIN PRAGMA query_only(1)") == .unreadable)
        #expect(read("EXPLAIN QUERY PLAN PRAGMA query_only = ON") == .unreadable)
        #expect(read("EXPLAIN") == .unreadable)
        #expect(read("SELECT 1") == nil)
    }
}

struct SQLCommonTableExpressionsTests {
    private static let postgreSQL = SQLLexicalReadings.resolve(databaseTypeId: "PostgreSQL", declared: nil, session: nil)
        .execution

    private func parts(_ sql: String) -> (main: String, bodies: [String])? {
        guard let reading = SQLCommonTableExpressions.read(sql, grammar: Self.postgreSQL) else { return nil }
        let text = sql as NSString
        return (text.substring(from: reading.mainStatement), reading.bodies.map(text.substring(with:)))
    }

    @Test("Each body and the main statement are found")
    func bodiesAndMain() {
        let sql = "WITH RECURSIVE a(n) AS (SELECT 1), \"b\" AS NOT MATERIALIZED (DELETE FROM t RETURNING 1) REPLACE INTO x"
        #expect(parts(sql)?.main == "REPLACE INTO x")
        #expect(parts(sql)?.bodies == ["SELECT 1", "DELETE FROM t RETURNING 1"])
    }

    @Test("ClickHouse expressions, SEARCH clauses and a parenthesised query are read", arguments: [
        ("WITH 1 AS one, sum(x) AS s SELECT one", "SELECT one"),
        ("WITH t AS (SELECT 1) SEARCH DEPTH FIRST BY id SET ord SELECT * FROM t", "SELECT * FROM t"),
        ("WITH t AS (SELECT 1) (SELECT 1) UNION (SELECT 2)", "(SELECT 1) UNION (SELECT 2)"),
        ("(WITH t AS (SELECT 1) SELECT 2)", "SELECT 2)"),
    ])
    func otherShapes(sql: String, main: String) {
        #expect(parts(sql)?.main == main)
    }

    @Test("A SEARCH or CYCLE column named as a keyword of the clause is a column", arguments: [
        ("WITH t(set) AS (SELECT 1) SEARCH DEPTH FIRST BY set SET values UPDATE x SET a = 1", "UPDATE x SET a = 1"),
        ("WITH t(a, set) AS (SELECT 1, 2) SEARCH BREADTH FIRST BY a, set SET set DELETE FROM x", "DELETE FROM x"),
        ("WITH t(set) AS (SELECT 1) CYCLE set SET set TO 'y' DEFAULT 'n' USING values SELECT 2", "SELECT 2"),
        ("WITH t(a) AS (SELECT 1) SEARCH DEPTH FIRST BY a SET ord CYCLE a SET set USING p SELECT 2", "SELECT 2"),
        ("WITH t(a, b) AS (SELECT 1, 2) SEARCH DEPTH FIRST BY a DESC NULLS LAST, b SET ord SELECT 2", "SELECT 2"),
        ("WITH t(gr\u{F6}\u{DF}e) AS (SELECT 1) SEARCH DEPTH FIRST BY gr\u{F6}\u{DF}e SET \"o\u{A0}d\" SELECT 2",
         "SELECT 2"),
    ])
    func searchClauseColumns(sql: String, main: String) {
        #expect(parts(sql)?.main == main)
    }

    @Test("A body after a SEARCH clause over a column named set is read")
    func bodyAfterSearchClause() {
        let sql = "WITH t(set) AS (SELECT 1) SEARCH DEPTH FIRST BY set SET values, d AS (DELETE FROM x) SELECT 2"
        #expect(parts(sql)?.main == "SELECT 2")
        #expect(parts(sql)?.bodies == ["SELECT 1", "DELETE FROM x"])
    }

    @Test("A list this reader does not know is unreadable", arguments: [
        "WITH",
        "WITH x AS (SELECT 1)",
        "WITH p AS PROCEDURE () RETURNS INT AS $$ SELECT 1 $$ CALL p()",
        "WITH x AS (SELECT 1) , ",
        "WITH x AS (SELECT 1) SEARCH DEPTH FIRST BY U&\"a\", set SET ord SELECT 1",
        "WITH x AS (SELECT 1) SEARCH BY a SET ord SELECT 1",
        "WITH x AS (SELECT 1) SEARCH DEPTH FIRST BY a SET ord",
        "WITH x AS (SELECT 1) CYCLE a RESTRICT SELECT 1",
        "WITH x AS (SELECT 1) SEARCH DEPTH FIRST BY a SET ord\u{A0}values UPDATE t SET a = 1",
        "WITH x AS (SELECT 1) SEARCH DEPTH FIRST BY a SET \u{20AC}values UPDATE t SET a = 1",
        "WITH x AS (SELECT 1) SEARCH DEPTH FIRST BY a\u{A0}set SET values UPDATE t SET a = 1",
        "WITH x AS (SELECT 1) CYCLE a SET c USING p\u{200B}values UPDATE t SET a = 1",
        "SELECT 1",
    ])
    func unknownList(sql: String) {
        #expect(parts(sql) == nil)
    }
}

struct SQLPreparedStatementTests {
    private static let mySQL = SQLLexicalReadings.resolve(databaseTypeId: "MySQL", declared: nil, session: nil).execution

    @Test("What a PREPARE stores is found as text or as a statement")
    func preparedBody() {
        let text = "PREPARE s FROM 'DROP TABLE t'"
        #expect(SQLPreparedStatement.body(in: text, grammar: Self.mySQL) == .text(at: 15))
        let statement = "PREPARE q (int) AS DELETE FROM t"
        #expect(SQLPreparedStatement.body(in: statement, grammar: Self.mySQL) == .statement(at: 19))
        #expect(SQLPreparedStatement.body(in: "PREPARE TRANSACTION 'x'", grammar: Self.mySQL) == nil)
        #expect(SQLPreparedStatement.body(in: "SELECT 1", grammar: Self.mySQL) == nil)
    }
}
