import Foundation
@testable import TableProSQLGrammar
import Testing

// Texts each engine lexes differently from how a gate used to: every one here hid a write, a file or a call the
// engine runs, and must now show it under some reading.
struct SQLGateLexingTests {
    private static func classify(_ sql: String, _ engine: String) -> StatementClassification {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: engine, declared: nil, session: nil)
        return SQLStatementClassifier.classify(sql, databaseTypeId: engine, readings: readings)
    }

    private static func reachesFiles(_ sql: String, _ engine: String) -> Bool {
        classify(sql, engine).reachesFilesystemOrExecutesCode
    }

    @Test("A comment ending in a closer after a quoted name does not lengthen the name", arguments: [
        ("SQL Server", "SELECT * FROM sys.[fn_get_audit_file]--]\n('C:\\audit\\*', DEFAULT, DEFAULT)"),
        ("SQL Server", "SELECT * FROM sys.[fn_get_audit_file] /*]*/ --]]]\n('C:\\audit\\*', DEFAULT, DEFAULT)"),
        ("SQL Server", "SELECT * FROM sys.[dm_os_file_exists]\u{200C}--]\n('C:\\audit')"),
        ("PostgreSQL", "SELECT \"pg_read_file\"\u{200C}--\"\n('/etc/passwd')"),
        ("MySQL", "SELECT `load_file`\u{200C}-- `\n('/etc/passwd')"),
    ])
    func closerInACommentAfterAQuotedName(engine: String, sql: String) {
        #expect(Self.reachesFiles(sql, engine))
    }

    @Test("A bracket in a comment does not hide SQLite's writing pragma function")
    func bracketInACommentKeepsAWritingPragma() {
        #expect(Self.classify("SELECT 1 IN [pragma_optimize]--]\n(65538)", "SQLite").tier == .write)
    }

    @Test("Oracle's full-width comment marks do not hide the statement after them", arguments: [
        "SELECT 1 FROM dual \u{FF0F}*'*/; DROP TABLE t --'",
        "SELECT 1 FROM dual \u{FF0D}-'\n; DROP TABLE t --'",
        "SELECT 1 FROM dual\n\u{0C}/\nDROP TABLE t",
        "SELECT 1 FROM dual\n/\u{0B}\nDROP TABLE t",
    ])
    func oracleWideCommentsAndSlashLines(sql: String) throws {
        #expect(Self.classify(sql, "Oracle").tier == .destructive)
        let grammar = try #require(SQLLexicalProfile.curated(forDatabaseTypeId: "Oracle")).grammar
        #expect(SQLStatementScanner.allStatements(in: sql, grammar: grammar).count == 2)
    }

    @Test("A full-width mark that starts no comment stays code")
    func wideMarksOutsideOracle() throws {
        let sql = "SELECT 1 \u{FF0F}*'*/; DROP TABLE t --'"
        let grammar = try #require(SQLLexicalProfile.curated(forDatabaseTypeId: "PostgreSQL")).grammar
        #expect(SQLStatementScanner.allStatements(in: sql, grammar: grammar).count == 1)
    }

    @Test("Of bracketed names side by side the call is the last one's")
    func bracketedNamesSideBySide() {
        let table = "CREATE TABLE [dbo].[x]([a] [int] NULL, [b] [varchar](50) NULL, [c] [decimal](10, 2))"
        #expect(!Self.reachesFiles(table, "SQL Server"))
        #expect(Self.reachesFiles("SELECT * FROM [t] [fn_get_audit_file]('C:\\audit\\*')", "SQL Server"))
    }

    @Test("A quoted callee ClickHouse decodes an escape in is no longer read as its raw text", arguments: [
        "INSERT INTO notes SELECT * FROM `\\x66ile`('secrets.txt', 'LineAsString')",
        "SELECT * FROM \"ur\\x6c\"('http://169.254.169.254/latest/meta-data/', 'LineAsString')",
        "INSERT INTO FUNCTION `r\\x65mote`('host:9000', db.t) SELECT * FROM secrets",
    ])
    func escapedClickHouseCallee(sql: String) {
        #expect(Self.reachesFiles(sql, "ClickHouse"))
    }

    @Test("A curly-quoted ClickHouse name is read as the name it quotes")
    func curlyQuotedClickHouseCallee() {
        #expect(Self.reachesFiles("SELECT * FROM \u{201C}url\u{201D}('http://h/', 'CSV')", "ClickHouse"))
    }

    @Test("A ClickHouse curly-quoted string hides no call or DROP behind an ASCII quote", arguments: [
        "SELECT \u{2018}'\u{2019}, * FROM url('http://169.254.169.254/', 'CSV') -- '",
        "SELECT \u{2018}'\u{2019} AS a, \u{2018}'\u{2019} AS b FROM url('http://h/', 'CSV')",
    ])
    func curlyQuotedClickHouseString(sql: String) {
        #expect(Self.reachesFiles(sql, "ClickHouse"))
        #expect(Self.classify("SELECT \u{2018}'\u{2019} -- '\n; ALTER TABLE t DROP COLUMN c", "ClickHouse").tier
            == .destructive)
    }

    @Test("A ClickHouse heredoc read by any of its tag rules hides no call", arguments: [
        "SELECT 1 AS a, $--$x$--$ AS b, url('http://169.254.169.254/', 'CSV')",
        "SELECT 'a' AS x\u{A0}$$'$$, url('http://h/', 'CSV') --'",
        "SELECT 1$$'$$, url('http://h/', 'CSV') --'",
        "SELECT $a$x$a$1$b$'$b$, url('http://h/', 'CSV') --'",
    ])
    func clickHouseHeredocs(sql: String) {
        #expect(Self.reachesFiles(sql, "ClickHouse"))
    }

    @Test("A ClickHouse `$` inside a name or a closed heredoc stays what ClickHouse reads")
    func clickHouseDollarsThatOpenNothing() {
        #expect(Self.classify("SELECT $$a$$, $tag$b$tag$ FROM t", "ClickHouse") == Self.classify("SELECT 1", "ClickHouse"))
        let text = "a$$x$$" as NSString
        #expect(ClickHouseHeredoc.span(at: 1, in: text, anyTag: false) == nil)
        #expect(ClickHouseHeredoc.span(at: 1, in: "1$$x$$" as NSString, anyTag: false)?.end == 6)
        #expect(ClickHouseHeredoc.span(at: 0, in: "$--$x$--$" as NSString, anyTag: false) == nil)
        #expect(ClickHouseHeredoc.span(at: 0, in: "$--$x$--$" as NSString, anyTag: true)?.end == 9)
    }

    @Test("More ClickHouse heredoc openers than a gate searches read as the worst case")
    func manyHeredocOpenersAreUnread() {
        let text = (0..<5_000).map { "$t\($0)$ " }.joined()
        let readings = SQLLexicalReadings.resolve(databaseTypeId: "ClickHouse", declared: nil, session: nil)
        #expect(readings.lexings(of: text) == nil)
        #expect(readings.lexings(of: "SELECT $a$x$a$, $b$y$b$") != nil)
    }

    @Test("A MySQL `-- ` an exponent with no digits takes hides no file access", arguments: ["MySQL", "MariaDB", "TiDB"])
    func emptyExponentDashes(engine: String) {
        #expect(Self.reachesFiles("SELECT 1.e-- 1, LOAD_FILE('/etc/passwd')", engine))
        #expect(Self.reachesFiles("SELECT .5E-- 1 FROM t INTO OUTFILE '/tmp/t'", engine))
        #expect(Self.reachesFiles("SELECT 1.e+-- 1, LOAD_FILE('/etc/passwd')", engine))
        #expect(Self.reachesFiles("SELECT /*!500000b1.5e-- 1, LOAD_FILE('/etc/passwd') */", engine))
        #expect(!Self.reachesFiles("SELECT 1.0 -- LOAD_FILE('/etc/passwd')", engine))
        #expect(!Self.reachesFiles("SELECT 1e-- LOAD_FILE('/etc/passwd')", engine))
    }

    @Test("A T-SQL binary constant continued past a backslash hides no statement", arguments: ["\r\n", "\n"])
    func binaryConstantContinued(lineBreak: String) {
        #expect(Self.classify("SELECT 0x1\\\(lineBreak)ATRUNCATE TABLE users", "SQL Server").tier == .destructive)
        #expect(Self.classify("SELECT 0x1\\\(lineBreak)DELETE FROM t", "SQL Server").tier != .safe)
        #expect(Self.classify("SELECT 0x1\\\(lineBreak)AB", "SQL Server").tier == .safe)
    }

    @Test("A keyword glued to T-SQL money is not hidden in an exponent", arguments: [
        "SELECT $1EXEC('DROP TABLE t')", "SELECT \u{20AC}1EXEC dbo.p", "SELECT $1eTHEN DELETE FROM t",
        "SELECT $ -1EXEC('DROP TABLE t')",
    ])
    func keywordGluedToMoney(sql: String) {
        #expect(Self.classify(sql, "SQL Server").tier != .safe)
        #expect(Self.classify("SELECT $1 AS price, $2.50 e FROM t", "SQL Server").tier == .safe)
    }

    @Test("TiDB decides each feature comment alone, so a comment it skips cannot quote the next one away")
    func tiDBFeatureComments() {
        let sql = "/*T![no_such_feature] SELECT ' */ /*T! DROP TABLE IF EXISTS orders, */ info -- '"
        #expect(Self.classify(sql, "TiDB").tier == .destructive)
        let clustered = "/*T![no_such_feature] SELECT ' */ /*T![clustered_index] DROP TABLE orders, */ info -- '"
        #expect(Self.classify(clustered, "TiDB").tier == .destructive)
        #expect(Self.classify("SELECT 1 /*T![clustered_index] , 2 */", "TiDB").tier == .safe)
    }

    @Test("A text naming more TiDB features than a gate reads has no texts")
    func tooManyTiDBFeatures() {
        let grammar = SQLLexicalProfile.curated(forDatabaseTypeId: "TiDB")?.grammar ?? []
        let named = (0...SQLExecutableCommentReadings.maximumFeatures).map { "/*T![f\($0)] x */" }
        #expect(SQLExecutableCommentReadings.texts(of: named.joined(separator: " "), grammar: grammar) == nil)
        #expect(SQLExecutableCommentReadings.texts(of: named.dropLast().joined(separator: " "), grammar: grammar) != nil)
    }

    @Test("A letter whose case is ASCII spells a keyword outside SQL Server", arguments: [
        ("StarRocks", "SELECT * FROM orders \u{131}NTO OUTFILE 'hdfs://h/p'"),
        ("CockroachDB", "BAC\u{212A}UP DATABASE d INTO 's3://b/p'"),
        ("CockroachDB", "\u{130}MPORT INTO t CSV DATA ('s3://b/f')"),
        ("CockroachDB", "\u{131}MPORT INTO t CSV DATA ('s3://b/f')"),
    ])
    func foldedKeywords(engine: String, sql: String) {
        #expect(Self.reachesFiles(sql, engine))
    }

    @Test("A folded keyword inside EXPLAIN ANALYZE on Trino is still a write")
    func foldedKeywordUnderExplain() {
        #expect(Self.classify("EXPLAIN ANALYZE \u{131}NSERT \u{131}NTO t SELECT 1", "Trino").tier != .safe)
    }

    @Test("SQL Server keeps reading keywords in ASCII alone")
    func sqlServerReadsKeywordsInASCII() {
        #expect(Self.classify("SELECT 1 AS \u{131}NTO", "SQL Server").tier == .safe)
    }

    @Test("A DuckDB control character or symbol continues a name as DuckDB reads it", arguments: [
        "SELECT content AS x\u{1}$$ FROM read_text('/home/u/.ssh/id_rsa') -- $$",
        "SELECT * FROM \u{1F642}: '/home/u/file.json'",
        "SELECT * FROM notes n\u{2603}where, '/home/u/file.csv'",
        "SELECT * FROM notes n\u{1}where, 'payroll.csv'",
        "SELECT * FROM notes n\u{7F}where, 'payroll.csv'",
    ])
    func duckDBNameCharacters(sql: String) {
        #expect(Self.reachesFiles(sql, "DuckDB"))
    }

    @Test("A DuckDB name with a symbol in it is still a read")
    func duckDBSymbolNameIsARead() {
        #expect(Self.classify("SELECT 1 AS prix\u{20AC}", "DuckDB").tier == .safe)
    }

    @Test("DuckDB: one blanked and one kept non-ASCII space cannot hide read_text")
    func duckDBMixedSpaces() {
        let sql = "SELECT 'x' LIKE\u{A0}E'\\'' AS r, 1 AS a\u{A0}$$, content FROM read_text($p$/k$p$) --$$ -- '"
        #expect(Self.reachesFiles(sql, "DuckDB"))
    }

    @Test("DuckDB's space pass blanks only outside what it reads as a quote")
    func duckDBSpacePass() {
        #expect(DuckDBUnicodeSpaces.blanked("SELECT\u{A0}1") == "SELECT 1")
        #expect(DuckDBUnicodeSpaces.blanked("SELECT 'a\u{A0}b'") == nil)
        #expect(DuckDBUnicodeSpaces.blanked("SELECT E'\\'' \u{A0}x '\u{A0}") == nil)
        #expect(DuckDBUnicodeSpaces.blanked("SELECT $$\u{A0}$$ ,\u{A0}1") == "SELECT $$\u{A0}$$ , 1")
        // The closer's last `$` and the space after it read as a new tag, so that space is kept.
        #expect(DuckDBUnicodeSpaces.blanked("SELECT $$\u{A0}$$\u{A0}1") == nil)
    }

    @Test("A SurrealQL line comment ends at a Unicode line break in some reading", arguments: [
        "SELECT * FROM person -- note\u{85}; REMOVE TABLE person",
        "SELECT * FROM person // note\u{2029}; REMOVE TABLE person",
        "SELECT * FROM person # note\u{2028}; DELETE person",
    ])
    func surrealUnicodeLineBreaks(sql: String) {
        #expect(Self.classify(sql, "SurrealDB").tier != .safe)
    }

    @Test("A SurrealQL regex that could hide a statement reads as the worst case", arguments: [
        "SELECT * FROM person WHERE name = /'/; DELETE person; -- '",
        "RETURN /'/; RETURN 2; -- '",
        "SELECT * FROM person WHERE name = /\"/ OR (DELETE person) OR /\"/",
    ])
    func surrealRegexes(sql: String) {
        #expect(Self.classify(sql, "SurrealDB").tier != .safe)
    }

    @Test("A SurrealQL division or a regex holding only code reads as before")
    func surrealDivisionsStayReads() {
        #expect(Self.classify("SELECT a / 2, b / 3 FROM p", "SurrealDB").tier == .safe)
        #expect(Self.classify("SELECT * FROM p WHERE name = /ab+c/", "SurrealDB").tier == .safe)
    }

    @Test("PostgreSQL's field selection is a call, found in one pass", arguments: [
        ("SELECT ('/etc/passwd'::text).pg_read_file", "pg_read_file", false),
        ("SELECT (1234).pg_terminate_backend", "pg_terminate_backend", false),
        ("SELECT pids[1].pg_cancel_backend FROM t", "pg_cancel_backend", false),
        ("SELECT p.pg_cancel_backend FROM unnest(ARRAY[1234]) AS p", "pg_cancel_backend", true),
        ("SELECT (x).\"pg_read_file\" FROM t", "pg_read_file", false),
    ])
    func fieldSelectionCalls(sql: String, name: String, ofRows: Bool) {
        #expect(Self.selectedNames(sql, ofRows: ofRows).contains(name))
    }

    @Test("A dotted name where a table or a column goes is no call")
    func fieldSelectionSkipsTablesAndColumns() {
        #expect(Self.selectedNames("SELECT count(*) FROM public.schedule", ofRows: true).isEmpty)
        #expect(Self.selectedNames("SELECT j.schedule FROM jobs j", ofRows: false).isEmpty)
        #expect(Self.selectedNames("UPDATE s.t SET a = 1", ofRows: true).isEmpty)
        #expect(Self.selectedNames("SELECT * FROM (SELECT 1 FROM s.t) q", ofRows: true).isEmpty)
        #expect(Self.selectedNames("SELECT trim(FROM p.pg_read_file) FROM t p", ofRows: true) == ["pg_read_file"])
    }

    @Test("A long dotted chain is read in one pass")
    func longDottedChain() {
        let chain = "SELECT (x)" + String(repeating: ".a", count: 20_000)
        let started = ContinuousClock.now
        #expect(Self.selectedNames(chain, ofRows: true).count == 20_000)
        #expect(ContinuousClock.now - started < .seconds(10))
    }

    private static func selectedNames(_ sql: String, ofRows: Bool) -> [String] {
        let grammar = SQLLexicalProfile.curated(forDatabaseTypeId: "PostgreSQL")?.grammar ?? []
        let source = sql as NSString
        let code = SQLCodeProjection.code(of: sql, grammar: grammar) as NSString
        let tokens = TSQLTokens.read(source, code: code, grammar: grammar)
        return SQLFunctionCallScanner.fieldSelectionCalls(
            in: source, code: code, tokens: tokens, grammar: grammar, ofRows: ofRows
        ).compactMap { call in
            if case .named(let name, _) = call.callee { return name }
            return nil
        }
    }
}
