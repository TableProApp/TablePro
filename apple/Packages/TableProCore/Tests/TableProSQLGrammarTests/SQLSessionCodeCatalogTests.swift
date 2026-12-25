import Foundation
@testable import TableProSQLGrammar
import Testing

struct SQLSessionCodeCatalogTests {
    // The probe schema on Oracle 23 Free and DM8: MOVEB runs ALTER SESSION SET CURRENT_SCHEMA (SET SCHEMA on DM8),
    // TRG fires on T and calls it, V selects it, GP is a global temporary table that keeps rows for the session.
    private static let rows: [[String?]] = [
        ["F", "MOVEB"], ["F", "DBMS_LOB"], ["T", "T"], ["V", "V"], ["G", "GP"],
        ["U", "L3APP"], ["U", "L3B"], ["S", "L3APP"],
    ]
    private static let catalog = SQLSessionCodeCatalog(rows: rows)
    private static let grammar = SQLLexicalReadings.resolve(databaseTypeId: "Oracle", declared: nil, session: nil)
        .execution

    private func reach(_ sql: String, in catalog: SQLSessionCodeCatalog = catalog) -> SQLCodeReach {
        catalog.reach(of: sql, grammar: Self.grammar)
    }

    @Test("A function named bare in a query or an UPDATE, a view over one and a package call run code", arguments: [
        "SELECT a FROM t WHERE b < moveb",
        "UPDATE t SET a = moveb",
        "SELECT * FROM v",
        "SELECT dbms_lob.getlength(c) FROM t",
        "SELECT \"MOVEB\" FROM dual",
        "select x from \"v\"",
    ])
    func namedCodeRuns(sql: String) {
        #expect(reach(sql).runsCode)
    }

    @Test("A write to a table with a trigger runs code, a read of it does not", arguments: [
        ("INSERT INTO t (a) VALUES (1)", true),
        ("DELETE FROM t", true),
        ("MERGE INTO t USING s ON (t.a = s.a) WHEN MATCHED THEN UPDATE SET b = 1", true),
        ("SELECT * FROM t", false),
        ("WITH x AS (SELECT * FROM t) SELECT * FROM x", false),
    ])
    func triggers(sql: String, runs: Bool) {
        #expect(reach(sql).runsCode == runs)
    }

    @Test("A name only a literal or a comment holds, or the session's own schema, runs nothing", arguments: [
        "SELECT 'moveb' FROM orders",
        "SELECT a FROM orders -- moveb",
        "SELECT a /* v */ FROM orders",
        "SELECT a FROM l3app.orders",
        "SELECT 1e5 FROM orders",
    ])
    func noCode(sql: String) {
        #expect(!reach(sql).runsCode)
    }

    @Test("A name qualified by another schema, or one behind a database link, is not known to run nothing", arguments: [
        "SELECT a FROM l3b.orders",
        "SELECT a FROM orders@remote",
    ])
    func unreadObjects(sql: String) {
        #expect(reach(sql).runsCode)
    }

    @Test("A trigger on DDL or on the database makes every write run code, never a read")
    func statementTriggers() {
        let catalog = SQLSessionCodeCatalog(rows: Self.rows + [["D", "AUDIT_DDL"]])

        #expect(reach("CREATE TABLE x (a NUMBER)", in: catalog).runsCode)
        #expect(reach("INSERT INTO orders VALUES (1)", in: catalog).runsCode)
        #expect(!reach("SELECT * FROM orders", in: catalog).runsCode)
    }

    @Test("A write that names a session temporary table, or code that may fill one, writes session rows", arguments: [
        ("INSERT INTO gp VALUES (1)", true),
        ("UPDATE \"GP\" SET a = 2", true),
        ("CALL fill_report()", true),
        ("BEGIN fill_report; END;", true),
        ("INSERT INTO orders VALUES (1)", false),
        ("SELECT * FROM gp", false),
    ])
    func sessionRows(sql: String, writes: Bool) {
        #expect(reach(sql).writesSessionRows == writes)
    }

    @Test("A read that calls code the catalog lists, or names anything in another schema, may fill a temporary table",
          arguments: [
              ("SELECT moveb FROM dual", true),
              ("SELECT * FROM v", true),
              ("SELECT l3b.fill_report(1) FROM dual", true),
              ("SELECT \"L3B\".\"FILL\"() FROM dual", true),
              ("SELECT l3b.fill_report FROM dual", true),
              ("SELECT * FROM l3b.orders", true),
              ("SELECT * FROM gp", false),
              ("SELECT fill_report(1) FROM orders", false),
          ])
    func readsCallingCode(sql: String, writes: Bool) {
        #expect(reach(sql).writesSessionRows == writes)
    }

    @Test("A read after DDL fills a table when it calls any function, or follows DDL that may have made code")
    func readsAfterCatalogChange() {
        let plain = SQLScriptCatalogChange()
        let made = SQLScriptCatalogChange(createdCode: true)
        let noTables = SQLSessionCodeCatalog(rows: [["F", "MOVEB"], ["S", "L3APP"]])

        func writes(_ sql: String, _ change: SQLScriptCatalogChange, in catalog: SQLSessionCodeCatalog = Self.catalog) -> Bool {
            catalog.reachAfterCatalogChange(of: sql, grammar: Self.grammar, after: change).writesSessionRows
        }

        #expect(writes("SELECT fill_report(1) FROM dual", plain))
        #expect(writes("SELECT moveb FROM dual", plain))
        #expect(writes("SELECT * FROM new_view", made))
        #expect(!writes("SELECT * FROM orders", plain))
        #expect(!writes("SELECT count(*) FROM orders", plain))
        #expect(!writes("SELECT fill_report(1) FROM dual", made, in: noTables))
        #expect(writes("SELECT fill_report(1) FROM dual", SQLScriptCatalogChange(createdSessionTable: true), in: noTables))
    }

    @Test("A CREATE of code, a view or a synonym, and a block or a call, may make code a later read reaches", arguments: [
        ("CREATE OR REPLACE FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END;", true),
        ("CREATE VIEW v2 AS SELECT * FROM orders", true),
        ("CREATE SYNONYM s FOR l3b.f", true),
        ("BEGIN EXECUTE IMMEDIATE 'CREATE VIEW v3 AS SELECT 1 x FROM dual'; END;", true),
        ("CALL make_code()", true),
        ("CREATE TABLE orders2 (id NUMBER)", false),
        ("CREATE GLOBAL TEMPORARY TABLE gp2 (id INT) ON COMMIT PRESERVE ROWS", false),
        ("INSERT INTO orders VALUES (1)", false),
        ("SELECT * FROM orders", false),
        ("COMMIT", false),
    ])
    func codeCreation(sql: String, creates: Bool) {
        #expect(SQLSessionCodeCatalog.createsCode(sql, grammar: Self.grammar) == creates)
    }

    @Test("The marker names the current schema's owner, and leaves out the system schemas")
    func markerQueries() {
        let dameng = SQLSessionCodeCatalog.markerQuery(forDatabaseTypeId: "Dameng", systemSchemas: ["SYS", "CTISYS"])
        let oracle = SQLSessionCodeCatalog.markerQuery(forDatabaseTypeId: "Oracle", systemSchemas: ["SYS", "O'NE"])

        #expect(oracle.contains("WHERE o.OWNER = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')"))
        #expect(oracle.contains("LAST_DDL_TIME"))
        #expect(oracle.contains("NOT IN ('SYS', 'O''NE')"))
        #expect(!oracle.contains("'SCH'"))
        #expect(dameng.contains("OBJECT_TYPE = 'SCH'"))
        #expect(dameng.contains("NOT IN ('SYS', 'CTISYS')"))
        #expect(!dameng.contains("DUAL"))
        #expect(oracle.contains("FROM SYS.DUAL"))
        #expect(oracle.contains("SYSTIMESTAMP, 'HH24MISSFF6'"))
        #expect(dameng.contains("SYSTIMESTAMP, 'HH24MISSFF6'"))
    }

    @Test("A WITH list counts as the statement it belongs to", arguments: [
        ("WITH src AS (SELECT 1 AS id FROM dual) INSERT INTO gp SELECT id FROM src", false, true),
        ("WITH src AS (SELECT 1 AS id FROM dual) INSERT INTO t SELECT id FROM src", true, true),
        ("WITH src AS (SELECT * FROM t) SELECT * FROM src", false, false),
    ])
    func commonTableExpressions(sql: String, runs: Bool, writes: Bool) {
        #expect(reach(sql) == SQLCodeReach(runsCode: runs, writesSessionRows: writes))
    }

    @Test("A session command or transaction control fills no table, even when it names another schema", arguments: [
        "SET SCHEMA l3b",
        "COMMIT",
        "ROLLBACK TO SAVEPOINT before_load",
        "LOCK TABLE t IN EXCLUSIVE MODE",
        "ALTER SESSION SET CURRENT_SCHEMA = L3B",
    ])
    func rowlessStatements(sql: String) {
        #expect(!reach(sql).writesSessionRows)
        #expect(!SQLSessionCodeCatalog.unreadReach(of: sql, grammar: Self.grammar).writesSessionRows)
        #expect(!SQLSessionCodeCatalog.mayReachCode(sql, grammar: Self.grammar))
    }

    @Test("Reads, writes, DDL and blocks may reach code, so they need the catalog", arguments: [
        "SELECT * FROM t", "INSERT INTO t VALUES (1)", "ALTER TABLE t ADD (b NUMBER)", "BEGIN fill_report; END;",
    ])
    func statementsReachingCode(sql: String) {
        #expect(SQLSessionCodeCatalog.mayReachCode(sql, grammar: Self.grammar))
    }

    @Test("Another owner whose name differs from the current one only by case stays unread")
    func caseDistinctOwners() {
        let catalog = SQLSessionCodeCatalog(rows: [["U", "HR"], ["U", "hr"], ["S", "HR"]])

        #expect(reach("SELECT * FROM \"hr\".v", in: catalog).runsCode)
        #expect(!reach("SELECT * FROM orders", in: SQLSessionCodeCatalog(rows: [["U", "HR"], ["S", "HR"]])).runsCode)
    }

    @Test("A schema with no session temporary table never holds rows, whatever runs")
    func noSessionTables() {
        let catalog = SQLSessionCodeCatalog(rows: [["F", "MOVEB"], ["S", "L3APP"]])

        #expect(!reach("CALL fill_report()", in: catalog).writesSessionRows)
        #expect(catalog.schema == "L3APP")
    }

    @Test("Without a catalog every statement runs code, and only a write may fill a temporary table")
    func unread() {
        let read = SQLSessionCodeCatalog.unreadReach(of: "SELECT * FROM orders", grammar: Self.grammar)
        let write = SQLSessionCodeCatalog.unreadReach(of: "INSERT INTO orders VALUES (1)", grammar: Self.grammar)

        #expect(read == SQLCodeReach(runsCode: true, writesSessionRows: false))
        #expect(write == SQLCodeReach(runsCode: true, writesSessionRows: true))
    }

    @Test("DDL and anything that is no plain read or write may change the catalog", arguments: [
        ("CREATE OR REPLACE FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END;", "CREATE", true),
        ("DROP TRIGGER trg", "DROP", true),
        ("BEGIN NULL; END;", "BEGIN", true),
        ("", nil, true),
        ("select * from t", "select", false),
        ("UPDATE t SET a = 1", "UPDATE", false),
        ("SET SCHEMA hr", "SET", false),
    ])
    func catalogChanges(sql: String, head: String?, changes: Bool) {
        #expect(SQLSessionCodeCatalog.mayChange(afterStatementHeadedBy: head) == changes)
    }

    @Test("The DM8 query names no SYS.DUAL and lists schemas, and both leave out the system schemas")
    func queries() {
        let dameng = SQLSessionCodeCatalog.query(forDatabaseTypeId: "Dameng", systemSchemas: ["SYS", "CTISYS"])
        let oracle = SQLSessionCodeCatalog.query(forDatabaseTypeId: "Oracle", systemSchemas: ["SYS", "O'NE"])

        #expect(!dameng.contains("SYS.DUAL"))
        #expect(dameng.contains("OBJECT_TYPE = 'SCH'"))
        #expect(dameng.contains("'CLASS'"))
        #expect(dameng.contains("NOT IN ('SYS', 'CTISYS')"))
        #expect(oracle.contains("FROM SYS.DUAL"))
        #expect(oracle.contains("NOT IN ('SYS', 'O''NE')"))
        #expect(!oracle.contains("'CLASS'"))
    }

    @Test("Views, triggered tables and temporary tables are listed through public synonyms, views and other schemas")
    func queryReachesPublicSynonyms() {
        let query = SQLSessionCodeCatalog.query(forDatabaseTypeId: "Oracle", systemSchemas: ["SYS"])
        let publicOwners = "s.OWNER IN (SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA'), 'PUBLIC')"

        #expect(query.components(separatedBy: publicOwners).count - 1 == 4)
        #expect(query.components(separatedBy: "FROM SYS.ALL_DEPENDENCIES d").count - 1 == 3)
        #expect(query.contains("WHERE t.TEMPORARY = 'Y' AND t.DURATION = 'SYS$SESSION' AND t.TABLE_NAME NOT LIKE '##%'"
            + " AND t.OWNER NOT IN ('SYS')"))
    }

    @Test("Statements after DDL in a script count as running code and may fill a table the DDL created")
    func afterCatalogChange() {
        let empty = SQLSessionCodeCatalog(rows: [["S", "L3APP"]])

        let created = empty.reachAfterCatalogChange(
            of: "INSERT INTO gp VALUES (1)", grammar: Self.grammar, after: SQLScriptCatalogChange(createdSessionTable: true)
        )
        let plain = empty.reachAfterCatalogChange(
            of: "INSERT INTO orders VALUES (1)", grammar: Self.grammar, after: SQLScriptCatalogChange()
        )
        let read = Self.catalog.reachAfterCatalogChange(
            of: "SELECT * FROM gp", grammar: Self.grammar, after: SQLScriptCatalogChange(createdSessionTable: true)
        )

        #expect(created == SQLCodeReach(runsCode: true, writesSessionRows: true))
        #expect(plain == SQLCodeReach(runsCode: true, writesSessionRows: false))
        #expect(read == SQLCodeReach(runsCode: true, writesSessionRows: false))
    }

    @Test("Only a temporary table that preserves its rows on commit keeps them for the session", arguments: [
        ("CREATE GLOBAL TEMPORARY TABLE gp (id INT) ON COMMIT PRESERVE ROWS", true),
        ("create global temporary table gp (id int) on commit preserve rows", true),
        ("CREATE GLOBAL TEMPORARY TABLE gt (id INT) ON COMMIT DELETE ROWS", false),
        ("CREATE TABLE preserve_rows (temporary INT)", false),
        ("INSERT INTO gp VALUES ('TEMPORARY PRESERVE ROWS')", false),
    ])
    func sessionTables(sql: String, creates: Bool) {
        #expect(SQLSessionCodeCatalog.createsSessionTable(sql, grammar: Self.grammar) == creates)
    }
}

struct SQLSessionCodeCatalogCacheTests {
    private final class Reads: @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0
        private var markerRows: [[String?]] = [["O", "3", "2026-12-22 10:00:00"], ["U", "4", nil]]
        var total: Int { lock.withLock { count } }

        func read(schema: String) -> SQLSessionCodeCatalogRead {
            lock.withLock { count += 1 }
            return .rows([["F", "MOVEB"], ["S", schema]])
        }

        func marker() -> [[String?]] {
            lock.withLock { markerRows }
        }

        func moveMarker(to rows: [[String?]]) {
            lock.withLock { markerRows = rows }
        }
    }

    @Test("A schema's catalog is read once, apart from another schema's, and again once forgotten")
    func keptPerSchema() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))

        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        #expect(reads.total == 1)
        _ = try await cache.catalog(forSchema: "SALES", marker: reads.marker) { reads.read(schema: "SALES") }
        #expect(reads.total == 2)

        cache.forgetAll()
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        #expect(reads.total == 3)
    }

    @Test("A catalog is read again as soon as the marker moves, as when another session creates a function")
    func markerMoves() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))

        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        reads.moveMarker(to: [["O", "4", "2026-12-22 10:00:05"], ["U", "4", nil]])
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }

        #expect(reads.total == 2)
    }

    @Test("The marker's rows count in any order")
    func markerOrder() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))

        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        reads.moveMarker(to: [["U", "4", nil], ["O", "3", "2026-12-22 10:00:00"]])
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }

        #expect(reads.total == 1)
    }

    @Test("A catalog the row limit cut is kept as unknown, never as the rows it read, until the marker moves")
    func truncatedReads() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))
        let truncated = { () -> SQLSessionCodeCatalogRead in
            _ = reads.read(schema: "HR")
            return .truncated
        }

        let first = try await cache.catalog(forSchema: "HR", marker: reads.marker, read: truncated)
        let second = try await cache.catalog(forSchema: "HR", marker: reads.marker, read: truncated)
        #expect(first == nil)
        #expect(second == nil)
        #expect(reads.total == 1)

        reads.moveMarker(to: [["O", "2", "2026-12-22 10:00:09"]])
        let third = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        #expect(third?.schema == "HR")
        #expect(reads.total == 2)
    }

    @Test("A cut read for an unknown schema is not kept")
    func truncatedWithoutSchema() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))
        let truncated = { () -> SQLSessionCodeCatalogRead in
            _ = reads.read(schema: "HR")
            return .truncated
        }

        _ = try await cache.catalog(forSchema: nil, marker: reads.marker, read: truncated)
        _ = try await cache.catalog(forSchema: nil, marker: reads.marker, read: truncated)

        #expect(reads.total == 2)
    }

    @Test("A quoted lower-case schema is another schema than its upper-case spelling")
    func quotedSchemasStayApart() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))

        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        let quoted = try await cache.catalog(forSchema: "hr", marker: reads.marker) { reads.read(schema: "hr") }

        #expect(quoted?.schema == "hr")
        #expect(reads.total == 2)
    }

    @Test("A catalog read for an unknown schema is kept under the one the session reported")
    func keyedBySessionSchema() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))

        let first = try await cache.catalog(forSchema: nil, marker: reads.marker) { reads.read(schema: "HR") }
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }

        #expect(first?.schema == "HR")
        #expect(reads.total == 1)
    }

    @Test("An expired catalog is read again, whatever the marker says")
    func expires() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .zero)

        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }

        #expect(reads.total == 2)
    }

    @Test("A read that a forget overtook answers its caller and is not kept")
    func forgetDuringRead() async throws {
        let reads = Reads()
        let cache = SQLSessionCodeCatalogCache(lifetime: .seconds(3_600))

        let answered = try await cache.catalog(forSchema: "HR", marker: reads.marker) {
            cache.forgetAll()
            return reads.read(schema: "HR")
        }
        _ = try await cache.catalog(forSchema: "HR", marker: reads.marker) { reads.read(schema: "HR") }

        #expect(answered?.schema == "HR")
        #expect(reads.total == 2)
    }
}
