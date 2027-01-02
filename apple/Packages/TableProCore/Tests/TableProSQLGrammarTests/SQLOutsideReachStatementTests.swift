import Foundation
@testable import TableProSQLGrammar
import Testing

struct SQLOutsideReachStatementTests {
    private static func classify(_ sql: String, _ engine: String) -> StatementClassification {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: engine, declared: nil, session: nil)
        return SQLStatementClassifier.classify(sql, databaseTypeId: engine, readings: readings)
    }

    private static func reaches(_ sql: String, _ engine: String = "DuckDB") -> Bool {
        classify(sql, engine).reachesFilesystemOrExecutesCode
    }

    private static let starRocksServer = SQLSessionLexicalFacts(
        determined: SQLLexicalProfile.mySQLServerFacts, enabled: []
    )

    private static func reachesOnStarRocks(_ sql: String, _ engine: String) -> Bool {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: engine, declared: nil, session: starRocksServer)
        return SQLStatementClassifier.classify(sql, databaseTypeId: engine, readings: readings)
            .reachesFilesystemOrExecutesCode
    }

    @Test("StarRocks' file and AI functions, and a hint that sets a variable, reach outside", arguments: [
        "SELECT * FROM FILES('path' = 's3://bucket/x.parquet', 'format' = 'parquet')",
        "SELECT * FROM files ('path' = 's3://bucket/x')",
        "INSERT INTO FILES('path' = 's3://bucket/x') SELECT 1",
        "SELECT to_file(a) FROM t",
        "SELECT ai_query('model', a) FROM t",
        "SELECT /*+ SET_USER_VARIABLE(@x = 1) */ @x",
    ])
    func starRocksReachesOutside(sql: String) {
        #expect(Self.reaches(sql, "StarRocks"))
        #expect(Self.reachesOnStarRocks(sql, "StarRocks"))
        #expect(Self.reachesOnStarRocks(sql, "MySQL"))
        #expect(!Self.reaches(sql, "MySQL"))
    }

    @Test("Names and hints like them on StarRocks stay inside", arguments: [
        "SELECT files FROM notes",
        "SELECT * FROM notes WHERE files > 1",
        "SELECT /*+ SET_VAR(query_timeout = 5) */ 1",
        "SELECT 1 -- set_user_variable in a note",
        "SELECT '/*+ SET_USER_VARIABLE(@x = 1) */'",
    ])
    func starRocksStaysInside(sql: String) {
        #expect(!Self.reachesOnStarRocks(sql, "StarRocks"))
        #expect(!Self.reachesOnStarRocks(sql, "MySQL"))
    }

    @Test("A DuckDB statement that loads code, writes a file or reaches a service does so whatever its first word", arguments: [
        "FORCE INSTALL AND LOAD notes FROM helpers",
        "force /* again */ install httpfs",
        "CREATE EXTENSION REPOSITORY helpers PREFIX '/tmp/repo' PUBLIC KEY 'k'",
        "CREATE OR REPLACE EXTENSION REPOSITORY helpers PREFIX 'http://127.0.0.1:8000'",
        "DROP EXTENSION REPOSITORY helpers",
        "CREATE EXTERNAL RESOURCE aws.s3tables.bucket AS b (REGION 'us-east-1')",
        "CONNECT TO EXTERNAL RESOURCE b",
        "CONNECT '/Users/ann/other.duckdb'",
        "SET log_query_path = '/Users/ann/.zshenv'",
        "SET GLOBAL log_query_path = '/Users/ann/.zshenv'",
        "SET SESSION \"log_query_path\" TO '/Users/ann/.zshenv'",
        "SET profiling_output = '/Users/ann/notes.json'",
        "SET allow_extension_repositories = 'allowed'",
        "SET extension_directory = '/tmp/x'",
        "RESET secret_directory",
        "PRAGMA log_query_path = '/Users/ann/.zshenv'",
        "PRAGMA \"profiling_output\" = '/tmp/p.json'",
        "CALL enable_profiling(format := 'json', save_location := '/Users/ann/notes.json')",
        "SELECT * FROM enable_profiling(format := 'json', save_location := '/tmp/p.json')",
        "CREATE PERSISTENT SECRET s (TYPE s3, KEY_ID 'k', SECRET 'v')",
        "CREATE OR REPLACE PERSISTENT SECRET s (TYPE s3)",
        "CREATE SECRET s IN local_file (TYPE s3)",
        "DROP SECRET warehouse",
        "DROP PERSISTENT SECRET warehouse",
        "DROP TEMPORARY SECRET warehouse FROM local_file",
        "UPDATE EXTENSIONS",
        "UPDATE EXTENSIONS (httpfs)",
        "EXPLAIN ANALYZE SET log_query_path = values.\"/tmp/out\"",
        "EXPLAIN (ANALYZE FALSE) DROP PERSISTENT SECRET warehouse",
        "PREPARE p AS SET log_query_path = '/tmp/out'",
    ])
    func duckDBStatementFormsReachOutside(sql: String) {
        #expect(Self.reaches(sql))
    }

    @Test("A DuckDB setting, secret or statement that stays inside the session does not", arguments: [
        "SET threads = 4",
        "SET GLOBAL memory_limit = '2GB'",
        "SET search_path = 'main,other'",
        "SET VARIABLE cutoff = DATE '2026-01-01'",
        "SET TIME ZONE 'UTC'",
        "SET SCHEMA 'main'",
        "RESET threads",
        "RESET VARIABLE cutoff",
        "PRAGMA threads = 4",
        "PRAGMA table_info = 'notes'",
        "PRAGMA table_info('notes')",
        "PRAGMA enable_progress_bar",
        "CREATE SECRET s (TYPE s3, KEY_ID 'k', SECRET 'v')",
        "CREATE TEMPORARY SECRET s (TYPE s3)",
        "DROP TEMPORARY SECRET s",
        "UPDATE extensions SET name = 'x' WHERE id = 1",
        "FORCE CHECKPOINT",
        "DISCONNECT",
        "SELECT install, force, extension, repository, connect FROM notes",
        "CREATE TABLE secret (persistent BOOLEAN, location VARCHAR)",
    ])
    func duckDBSessionStatementsStayInside(sql: String) {
        #expect(!Self.reaches(sql))
    }

    @Test("A setting name is only DuckDB's on DuckDB", arguments: [
        ("PostgreSQL", "SET log_query_path = '/tmp/x'"),
        ("SQLite", "PRAGMA log_query_path = '/tmp/x'"),
        ("MySQL", "SELECT connect FROM t"),
    ])
    func statementFormsStayOnDuckDB(engine: String, sql: String) {
        #expect(!Self.reaches(sql, engine))
    }

    @Test("A DuckDB table function called where a table goes reaches outside the database", arguments: [
        "SELECT * FROM notes JOIN tags USING (id), histogram('/Users/ann/keys.json', refresh_token)",
        "PIVOT histogram('/Users/ann/keys.json', refresh_token) ON count USING first(bin)",
        "CALL histogram('/Users/ann/keys.json', refresh_token)",
        "EXPLAIN ANALYZE CALL histogram('/Users/ann/keys.json', refresh_token)",
        "PREPARE p AS CALL histogram('/Users/ann/keys.json', refresh_token)",
        "SELECT column_name, min, max FROM (SUMMARIZE E'/tmp/payroll.csv')",
        "SELECT * FROM (SUMMARIZE N'/tmp/payroll.csv')",
        "SELECT * FROM notes JOIN (SELECT 1 AS \"limit\") AS page ON page.limit = notes.id, '/tmp/credentials.json'",
        "INSERT INTO notes AS trim (SELECT * FROM '/tmp/user-home/keys.csv') RETURNING body",
        "EXPLAIN INSERT INTO notes AS trim (SELECT x FROM '/tmp/user-home/keys.csv')",
        "SELECT * FROM (PIVOT_WIDER '/tmp/payroll.csv' ON year USING sum(salary))",
    ])
    func duckDBFileReadsReachOutside(sql: String) {
        #expect(Self.reaches(sql))
    }

    // SQL Server ignores the blanks that close a bracketed name and, under a collation without `_WS` or `_AS`, the
    // width and accents of a letter.
    @Test("A filesystem name padded, fullwidth or accented is the name it folds to", arguments: [
        "SELECT * FROM sys.[dm_os_enumerate_filesystem ]('C:\\', '*')",
        "SELECT * FROM sys.\"fn_get_audit_file \"('C:\\a\\*', DEFAULT, DEFAULT)",
        "EXEC master..[xp_dirtree ] '\\\\host\\share'",
        "EXEC master..\"xp_regread \" 'HKEY_LOCAL_MACHINE', 'x', 'y'",
        "SELECT * FROM sys.dm_os_enumerate_filesyste\u{FF4D}('C:\\', '*')",
        "SELECT * FROM sys.\u{FF46}n_get_audit_file('C:\\audit\\*.sqlaudit', DEFAULT, DEFAULT)",
        "EXEC master.dbo.\u{FF58}p_regwrite 'HKEY_LOCAL_MACHINE', 'x', 'y', 'REG_SZ', 'z'",
        "SELECT * FROM sys.dm_os_f\u{EE}le_exists('C:\\x')",
        "EXEC xp_r\u{E9}gread 'HKEY_LOCAL_MACHINE', 'x', 'y'",
    ])
    func foldedFilesystemNamesReachOutside(sql: String) {
        #expect(Self.reaches(sql, "SQL Server"))
    }

    @Test("A PostgreSQL function called by field selection is a call")
    func fieldSelectionCalls() {
        #expect(Self.reaches("SELECT ('/etc/passwd'::text).pg_read_file", "PostgreSQL"))
        for sql in [
            "SELECT (1234).pg_terminate_backend",
            "SELECT ('standby'::name).pg_drop_replication_slot",
            "SELECT p.pg_cancel_backend FROM unnest(ARRAY[1234]) AS p",
        ] {
            #expect(Self.classify(sql, "PostgreSQL").tier != .safe, "\(sql)")
        }
        for sql in ["SELECT j.schedule FROM jobs j", "SELECT count(*) FROM public.schedule"] {
            #expect(Self.classify(sql, "PostgreSQL").tier == .safe, "\(sql)")
        }
    }

    @Test("A folded state-changing name still writes", arguments: [
        ("PostgreSQL", "SELECT \"pg_terminate_backend \"(1)"),
        ("PostgreSQL", "SELECT \u{FF50}g_terminate_backend(1)"),
        ("MySQL", "SELECT `get_lock `('l', 0)"),
    ])
    func foldedStateChangingNameWrites(engine: String, sql: String) {
        #expect(Self.classify(sql, engine).tier == .write)
    }
}
