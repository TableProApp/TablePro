import Foundation
import TableProSQLGrammar
import Testing

struct SQLReadOnlyFunctionCallsTests {
    private static func callsUnlisted(_ sql: String, _ engine: String, types: Set<String> = []) -> Bool {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: engine, declared: nil, session: nil)
        return SQLReadOnlyFunctionCalls.callsUnlistedFunction(sql, databaseTypeId: engine, readings: readings, typeNames: types)
    }

    @Test("A user function, a qualified or quoted name and a call in a later statement are unlisted", arguments: [
        "SELECT purge_orders()",
        "SELECT app.count(id) FROM orders",
        "SELECT `purge_orders`() FROM orders",
        "SELECT 1;\nSELECT purge_orders()",
    ])
    func userCallsAreUnlisted(sql: String) {
        #expect(Self.callsUnlisted(sql, "MySQL"))
    }

    @Test("Built-ins, a plain EXPLAIN and the engine's own types are listed")
    func builtinsAreListed() {
        #expect(!Self.callsUnlisted("SELECT COUNT(*), LOWER(name), DATE_FORMAT(at, '%Y') FROM orders", "MySQL"))
        #expect(!Self.callsUnlisted("EXPLAIN SELECT purge_orders()", "PostgreSQL"))
        #expect(!Self.callsUnlisted("SELECT total::numeric(10, 2) FROM orders", "PostgreSQL", types: ["numeric"]))
        #expect(Self.callsUnlisted("SELECT total::numeric(10, 2) FROM orders", "PostgreSQL"))
    }

    @Test("A call inside an executable comment is seen", arguments: [
        ("SELECT 1 /*! , audit_log('x') */", "MySQL"),
        ("SELECT 1 /*!80000 , audit_log('x') */ FROM orders", "MySQL"),
        ("SELECT 1 /*! , audit_log('x') */", "MariaDB"),
        ("SELECT 1 /*M! , audit_log('x') */", "MariaDB"),
        ("SELECT 1 /*! , audit_log('x') */", "OceanBase"),
        ("SELECT audit_log/*! (*/'x')", "MySQL"),
    ])
    func callInExecutableCommentIsUnlisted(sql: String, engine: String) {
        #expect(Self.callsUnlisted(sql, engine))
    }

    @Test("More versions than a gate reads one by one count as a call")
    func tooManyVersionsAreUnlisted() {
        let comments = (0...SQLExecutableCommentReadings.maximumVersions)
            .map { "/*!\(50_000 + $0) , 1 */" }
            .joined(separator: " ")
        #expect(Self.callsUnlisted("SELECT 1 \(comments)", "MySQL"))
    }

    @Test("An executable comment with no call of the user's, and an opener that is data, hold no call", arguments: [
        ("SELECT /*!40001 SQL_NO_CACHE */ id FROM orders", "MySQL"),
        ("SELECT 1 /*! , COUNT(*) */ FROM orders", "MySQL"),
        ("SELECT '/*! , audit_log(1) */' AS note", "MySQL"),
        ("SELECT 1 /* audit_log('x') */", "MySQL"),
        ("SELECT 1 /*M! , audit_log('x') */", "PostgreSQL"),
        ("SELECT 1 /*! , audit_log('x') */", "PostgreSQL"),
        ("SELECT 1 /*! , audit_log('x') */ FROM dual", "Dameng"),
        ("SELECT 1 /*! , audit_log('x') */ FROM dual", "Oracle"),
    ])
    func executableCommentWithoutCall(sql: String, engine: String) {
        #expect(!Self.callsUnlisted(sql, engine))
    }

    @Test("PostgreSQL's field selection from a value may call a function the user wrote", arguments: [
        "SELECT (42).purge_orders",
        "SELECT (o).\"purge_orders\" FROM orders o",
        "SELECT ids[1].purge_orders FROM batches",
        "EXPLAIN ANALYZE SELECT (42).purge_orders",
    ])
    func fieldSelectionIsUnlisted(sql: String) {
        #expect(Self.callsUnlisted(sql, "PostgreSQL"))
        #expect(Self.callsUnlisted(sql, "KingbaseES"))
    }

    @Test("A column named through its table, a plain EXPLAIN and another engine's field selection are listed")
    func qualifiedColumnIsListed() {
        #expect(!Self.callsUnlisted("SELECT o.id, shop.orders.note FROM shop.orders o", "PostgreSQL"))
        #expect(!Self.callsUnlisted("EXPLAIN SELECT (42).purge_orders", "PostgreSQL"))
        #expect(!Self.callsUnlisted("SELECT c.orders[0].total FROM customers c", "Redshift"))
        #expect(!Self.callsUnlisted("SELECT (SELECT id FROM orders LIMIT 1).id", "MySQL"))
    }

    @Test("A call DuckDB's own space pass reveals is seen")
    func callAfterDuckDBSpacePass() {
        let sql = "SELECT 'x' LIKE\u{A0}E'\\'' AS r, 1 AS a\u{A0}$$, purge_orders() --$$ -- '"
        #expect(Self.callsUnlisted(sql, "DuckDB"))
        #expect(!Self.callsUnlisted("SELECT 'a\u{A0}b', lower(name) FROM t", "DuckDB"))
    }

    @Test("The engines whose functions a query can call to write are the type ids the apps use")
    func writingEnginesAreTypeIds() {
        #expect(SQLReadOnlyFunctionCalls.queryFunctionsCanWrite == [
            "Oracle", "Dameng", "MySQL", "MariaDB", "OceanBase", "PostgreSQL", "CockroachDB", "PGlite", "KingbaseES",
            "SurrealDB",
        ])
        #expect(SQLReadOnlyFunctionCalls.builtins(forDatabaseTypeId: "Oracle").contains("NVL"))
        #expect(!SQLReadOnlyFunctionCalls.builtins(forDatabaseTypeId: "MySQL").contains("NVL"))
    }

    // Measured on Oracle 23ai with user functions of each name (apple/scripts/probes/check-match-recognize-calls.sh):
    // inside MEASURES and DEFINE none of them runs, outside the clause each does.
    @Test("MATCH_RECOGNIZE's navigation and row pattern are the clause's own on Oracle", arguments: [
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id MEASURES PREV(x.purge) AS p ALL ROWS PER MATCH "
            + "PATTERN (x+) DEFINE x AS PREV(x.purge) IS NULL OR x.purge < PREV(x.purge, 1))",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id MEASURES NEXT(x.purge) AS n ONE ROW PER MATCH "
            + "PATTERN (x) DEFINE x AS NEXT(x.purge) IS NOT NULL)",
        "SELECT * FROM orders MATCH_RECOGNIZE (PARTITION BY id ORDER BY id MEASURES FIRST(x.purge) AS f, "
            + "FINAL LAST(x.purge) AS l, RUNNING COUNT(*) AS c ONE ROW PER MATCH PATTERN (x+) DEFINE x AS FIRST(x.purge) > 0)",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id MEASURES CLASSIFIER() AS c, MATCH_NUMBER() AS m "
            + "ALL ROWS PER MATCH PATTERN (^ PERMUTE(x, y) {- z -} $) DEFINE x AS 1 = 1, y AS 1 = 1, z AS 1 = 1)",
        "SELECT * FROM (SELECT id FROM orders) MATCH_RECOGNIZE (ORDER BY id PATTERN (x) DEFINE x AS ABS(PREV(x.id)) > 0) mr",
    ])
    func rowPatternNavigationIsListed(sql: String) {
        #expect(!Self.callsUnlisted(sql, "Oracle"))
    }

    @Test("Outside MATCH_RECOGNIZE, and in a query nested in it, those names are a user's functions", arguments: [
        "SELECT prev(1) FROM dual",
        "SELECT first(1), last(1) FROM dual",
        "SELECT classifier(), match_number() FROM dual",
        "SELECT match_recognize(1) FROM dual",
        "SELECT pattern(1) FROM dual",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id PATTERN (x) DEFINE x AS x.purge > (SELECT prev(1) FROM dual))",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id MEASURES wipe() AS w PATTERN (x) DEFINE x AS 1 = 1)",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id PATTERN (x) DEFINE x AS pk.prev(x.id) > 0)",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id PATTERN (x) DEFINE x AS \"PREV\"(x.id) > 0)",
        "SELECT * FROM orders MATCH_RECOGNIZE (PARTITION BY prev(purge) ORDER BY id PATTERN (x) DEFINE x AS 1 = 1)",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id MEASURES pattern(wipe()) AS m PATTERN (x) DEFINE x AS 1 = 1)",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id MEASURES PREV(x.id) AS p PATTERN (x))",
        "SELECT * FROM orders MATCH_RECOGNIZE (DEFINE x AS PREV(x.id) > 0 PATTERN (x))",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id PATTERN (x) DEFINE x AS x.purge > "
            + "((SELECT 1 FROM dual WHERE 1 = 0) UNION ALL SELECT prev(1) FROM dual))",
        "SELECT * FROM orders MATCH_RECOGNIZE (ORDER BY id PATTERN (x) DEFINE x AS "
            + "EXISTS ((SELECT 1 FROM dual WHERE 1 = 0) UNION ALL SELECT prev(1) FROM dual))",
    ])
    func rowPatternNamesElsewhereAreUnlisted(sql: String) {
        #expect(Self.callsUnlisted(sql, "Oracle"))
    }

    @Test("An engine without MATCH_RECOGNIZE reads PREV as a user function")
    func rowPatternIsOracleOnly() {
        #expect(Self.callsUnlisted("SELECT * FROM t MATCH_RECOGNIZE (PATTERN (x) DEFINE x AS PREV(x.a) > 0)", "PostgreSQL"))
    }

    @Test("On SurrealDB only a stored body is unlisted: its built-ins are namespaced")
    func surrealStoredBodies() {
        #expect(Self.callsUnlisted("SELECT fn::mk() FROM ONLY person:one", "SurrealDB"))
        #expect(Self.callsUnlisted("RETURN api::invoke('/x')", "SurrealDB"))
        #expect(!Self.callsUnlisted("SELECT time::now(), string::lowercase(name), count() FROM person", "SurrealDB"))
    }
}
