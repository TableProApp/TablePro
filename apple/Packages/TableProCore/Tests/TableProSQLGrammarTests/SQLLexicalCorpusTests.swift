import Foundation
import TableProSQLGrammar
import Testing

/// The statement count each engine's server produced for texts that hide a statement behind a lexical trick,
/// measured on 2026-09-19 against PostgreSQL 17.11, MySQL 8.4.11, MariaDB 11.8.9, Azure SQL Edge 15.0, DM8 V8,
/// Oracle 23.26, DuckDB 1.5.2 and SQLite 3.54 (`scripts/probes/check-sql-lexical-grammar.sh` re-runs them), and the
/// DuckDB rows again on 2.0.0 and 1.5.4 on 2026-11-03. `executed` is
/// the count the execution grammar splits into, `plausible` the highest count any reading of the engine finds, which
/// is what a gate counts.
@Suite("SQL lexical corpus")
struct SQLLexicalCorpusTests {
    struct Case: CustomTestStringConvertible, Sendable {
        let engine: String
        let sql: String
        let executed: Int
        let plausible: Int
        let measured: String

        var testDescription: String { "\(engine): \(measured)" }
    }

    static let backslash = "SELECT 'C:\\' AS p; DROP TABLE lexer_canary"
    static let nestedComment = "SELECT 1 /* /* */ ' */; DROP TABLE lexer_canary; --'"
    static let bracket = "SELECT [it's] FROM lexer_t; DROP TABLE lexer_canary; SELECT 'x'"
    static let dollar = "SELECT $$it's$$; DROP TABLE lexer_canary; SELECT 'x'"
    static let nonASCIITag = "SELECT $ü$it's$ü$; DROP TABLE lexer_canary; SELECT 'x'"
    static let escapeString = "SELECT E'\\''; DROP TABLE lexer_canary; --'"
    static let escapeBytes = "SELECT b'\\''; DROP TABLE lexer_canary; --'"
    static let escapeBytesThenPlain = "SELECT b'\\'', '\\'; DROP TABLE lexer_canary; --'"
    static let hashComment = "SELECT 1 # '\n; DROP TABLE lexer_canary; -- '"
    static let mySQLEscape = "SELECT 'a\\'; DROP TABLE lexer_canary; -- '"
    static let doubledBracket = "SELECT 1 AS [a]]'b]; DROP TABLE lexer_canary; SELECT 'x'"
    static let alternativeQuote = "SELECT q'[it's]' FROM dual; DROP TABLE lexer_canary; --'"
    static let doubleSlash = "SELECT 1 FROM DUAL // '\n; DELETE FROM lexer_canary; -- '"
    static let carriageReturn = "SELECT 1 -- x\r; DROP TABLE lexer_canary"
    static let tightDashes = "SELECT 1 --x; DROP TABLE lexer_canary"
    static let tclParameter = "SELECT $a('); DROP TABLE lexer_canary; --'"
    static let gluedDollars = "SELECT 1 AS x$$; DROP TABLE lexer_canary; --$$"
    static let gluedNonASCIIDollars = "SELECT 1 AS é$$; DROP TABLE lexer_canary; --$$"
    static let tripleQuote = "SELECT '''it's'''; DROP TABLE lexer_canary; SELECT 'x'"
    static let escapedBacktick = "SELECT `\\`` FROM lexer_t; REMOVE TABLE lexer_canary; -- `"
    static let literalBackslashInBackticks = "SELECT `\\` FROM lexer_t; REMOVE TABLE lexer_canary; -- `"
    static let equivalentTag = "SELECT $K$ x $\u{212A}$ , $K$; DROP TABLE lexer_canary; -- $K$"
    static let continuedEscapeString = "SELECT E'x'\n'\\' || ' || '\\' ; DROP TABLE lexer_canary; --'"
    static let continuedPastVerticalTab = "SELECT E'x'\u{0B}\n'\\' || ' || '\\' ; DROP TABLE lexer_canary; --'"
    static let continuedPastComments = "SELECT e'x' -- c\r\n  -- d\n\t'\\' || ' || '\\' ; DROP TABLE lexer_canary; --'"
    static let escapeStringThenPlain = "SELECT E'x'\n'\\'; DROP TABLE lexer_canary; --'"
    static let continuedPastUnicodeSpace = "SELECT E'x'\u{00A0}\n'\\' || ' || '\\' ; DROP TABLE lexer_canary; --'"
    static let continuedEscapeBytes = "SELECT b'x'\n'\\' , ' , '\\' ; DROP TABLE lexer_canary; --'"
    static let backtickName = "SELECT 1 AS `'`; DROP TABLE lexer_canary; --'"
    static let semicolonInBackticks = "SELECT `a;b` FROM range(1) AS t(\"a;b\"); SELECT 2"

    static let cases: [Case] = [
        Case(engine: "PostgreSQL", sql: backslash, executed: 2, plausible: 2, measured: "PQexec ran the DROP"),
        Case(engine: "DuckDB", sql: backslash, executed: 2, plausible: 2, measured: "duckdb_query ran the DROP"),
        Case(engine: "SQL Server", sql: backslash, executed: 2, plausible: 2, measured: "the batch ran the DROP"),
        Case(engine: "SQLite", sql: backslash, executed: 2, plausible: 2, measured: "sqlite3 ran the DROP"),
        Case(engine: "Dameng", sql: backslash, executed: 2, plausible: 2, measured: "DM8 ran the DELETE"),
        Case(engine: "Oracle", sql: backslash, executed: 2, plausible: 2, measured: "ORA-03405 at the ;"),
        Case(engine: "MySQL", sql: backslash, executed: 1, plausible: 2, measured: "one string, 2 with NO_BACKSLASH"),

        Case(engine: "PostgreSQL", sql: nestedComment, executed: 2, plausible: 2, measured: "comments nest"),
        Case(engine: "DuckDB", sql: nestedComment, executed: 2, plausible: 2, measured: "comments nest"),
        Case(engine: "SQL Server", sql: nestedComment, executed: 2, plausible: 2, measured: "comments nest"),
        Case(engine: "MySQL", sql: nestedComment, executed: 1, plausible: 2, measured: "flat, the DROP stayed; Doris nests"),
        Case(engine: "SQLite", sql: nestedComment, executed: 1, plausible: 1, measured: "flat, the DROP stayed"),
        Case(engine: "Oracle", sql: nestedComment, executed: 1, plausible: 1, measured: "flat"),
        Case(engine: "Dameng", sql: nestedComment, executed: 1, plausible: 1, measured: "flat"),

        Case(engine: "SQL Server", sql: bracket, executed: 3, plausible: 3, measured: "[it's] is an identifier"),
        Case(engine: "SQLite", sql: bracket, executed: 3, plausible: 3, measured: "[it's] is an identifier"),
        Case(engine: "PostgreSQL", sql: bracket, executed: 1, plausible: 1, measured: "a syntax error"),
        Case(engine: "ClickHouse", sql: bracket, executed: 1, plausible: 1, measured: "[ is an array"),

        Case(engine: "PostgreSQL", sql: dollar, executed: 3, plausible: 3, measured: "PQexec ran the DROP"),
        Case(engine: "DuckDB", sql: dollar, executed: 3, plausible: 3, measured: "duckdb_query ran the DROP"),
        Case(engine: "Snowflake", sql: dollar, executed: 3, plausible: 3, measured: "$$ body, from the reference"),
        Case(engine: "Cassandra", sql: dollar, executed: 3, plausible: 3, measured: "$$ body, from the reference"),
        Case(engine: "SQLite", sql: dollar, executed: 1, plausible: 1, measured: "$$ is not a quote"),
        Case(engine: "MySQL", sql: dollar, executed: 1, plausible: 3, measured: "8.4 refuses $$, 9 reads it"),

        Case(engine: "PostgreSQL", sql: nonASCIITag, executed: 3, plausible: 3, measured: "$ü$ is a tag"),
        Case(engine: "DuckDB", sql: nonASCIITag, executed: 3, plausible: 3, measured: "$ü$ is a tag"),
        Case(engine: "Snowflake", sql: nonASCIITag, executed: 1, plausible: 1, measured: "only $$ quotes"),

        Case(engine: "PostgreSQL", sql: escapeString, executed: 2, plausible: 2, measured: "E'\\'' ran the DROP"),
        Case(engine: "DuckDB", sql: escapeString, executed: 2, plausible: 2, measured: "E'\\'' ran the DROP"),
        Case(engine: "SQLite", sql: escapeString, executed: 1, plausible: 1, measured: "no E'' prefix"),
        Case(engine: "CockroachDB", sql: escapeString, executed: 2, plausible: 2, measured: "e'\\'', from scan.go"),
        Case(engine: "CockroachDB", sql: escapeBytes, executed: 2, plausible: 2, measured: "b'\\'', from scan.go"),
        Case(engine: "CockroachDB", sql: escapeBytesThenPlain, executed: 2, plausible: 2, measured: "from scan.go"),
        Case(engine: "CockroachDB", sql: continuedEscapeString, executed: 2, plausible: 2, measured: "from scan.go"),
        Case(engine: "CockroachDB", sql: continuedEscapeBytes, executed: 2, plausible: 2, measured: "from scan.go"),

        Case(engine: "MySQL", sql: hashComment, executed: 2, plausible: 2, measured: "# is a comment"),
        Case(engine: "MariaDB", sql: hashComment, executed: 2, plausible: 2, measured: "# is a comment"),
        Case(engine: "PostgreSQL", sql: hashComment, executed: 1, plausible: 1, measured: "# is an operator"),

        Case(engine: "MySQL", sql: mySQLEscape, executed: 1, plausible: 2, measured: "one string by default"),
        Case(engine: "PostgreSQL", sql: mySQLEscape, executed: 2, plausible: 2, measured: "PQexec ran the DROP"),
        Case(engine: "SQL Server", sql: mySQLEscape, executed: 2, plausible: 2, measured: "the batch ran the DROP"),

        Case(engine: "SQL Server", sql: doubledBracket, executed: 3, plausible: 3, measured: "]] escapes"),
        Case(engine: "SQLite", sql: doubledBracket, executed: 1, plausible: 1, measured: "]] closes, the DROP stayed"),

        Case(engine: "Oracle", sql: alternativeQuote, executed: 2, plausible: 2, measured: "q'[it's]' is one literal"),
        Case(engine: "Dameng", sql: alternativeQuote, executed: 2, plausible: 2, measured: "DM8 ran the DELETE"),

        Case(engine: "Dameng", sql: doubleSlash, executed: 2, plausible: 2, measured: "// is a comment on DM8"),
        Case(engine: "ClickHouse", sql: doubleSlash, executed: 2, plausible: 2, measured: "// comment, from Lexer.cpp"),
        Case(engine: "Oracle", sql: doubleSlash, executed: 1, plausible: 1, measured: "// is not a comment"),

        Case(engine: "PostgreSQL", sql: carriageReturn, executed: 2, plausible: 2, measured: "CR ends --"),
        Case(engine: "SQL Server", sql: carriageReturn, executed: 2, plausible: 2, measured: "CR ends --"),
        Case(engine: "MySQL", sql: carriageReturn, executed: 1, plausible: 2, measured: "only LF ends --, CR too on OceanBase"),
        Case(engine: "SQLite", sql: carriageReturn, executed: 1, plausible: 1, measured: "only LF ends --"),

        Case(engine: "MySQL", sql: tightDashes, executed: 2, plausible: 2, measured: "--x is arithmetic"),
        Case(engine: "PostgreSQL", sql: tightDashes, executed: 1, plausible: 1, measured: "--x is a comment"),

        Case(engine: "SQLite", sql: tclParameter, executed: 2, plausible: 2, measured: "$a(') ran the DROP"),
        Case(engine: "PostgreSQL", sql: gluedDollars, executed: 2, plausible: 2, measured: "x$$ is an identifier"),
        Case(engine: "PostgreSQL", sql: gluedNonASCIIDollars, executed: 2, plausible: 2, measured: "é$$ ran the DROP"),
        Case(engine: "DuckDB", sql: gluedNonASCIIDollars, executed: 2, plausible: 2, measured: "é$$ ran the DROP"),

        Case(engine: "Spanner", sql: tripleQuote, executed: 3, plausible: 3, measured: "''' literal on GoogleSQL"),
        Case(engine: "BigQuery", sql: tripleQuote, executed: 3, plausible: 3, measured: "''' literal, from ZetaSQL"),

        Case(engine: "PostgreSQL", sql: equivalentTag, executed: 2, plausible: 2, measured: "scan.l compares tags with strcmp"),

        Case(engine: "PostgreSQL", sql: continuedEscapeString, executed: 2, plausible: 2, measured: "17.11 ran the DROP"),
        Case(engine: "PostgreSQL", sql: continuedPastVerticalTab, executed: 2, plausible: 2, measured: "17.11 ran the DROP"),
        Case(engine: "PostgreSQL", sql: continuedPastComments, executed: 2, plausible: 2, measured: "17.11 ran the DROP"),
        Case(engine: "PostgreSQL", sql: escapeStringThenPlain, executed: 1, plausible: 1, measured: "one string, kept"),
        Case(engine: "DuckDB", sql: continuedEscapeString, executed: 1, plausible: 2, measured: "1.5.4 ran the DROP"),
        Case(engine: "DuckDB", sql: continuedPastUnicodeSpace, executed: 1, plausible: 2, measured: "1.5.4 ran the DROP"),
        Case(engine: "DuckDB", sql: escapeStringThenPlain, executed: 2, plausible: 2, measured: "2.0.0 ran the DROP"),
        Case(engine: "DuckDB", sql: backtickName, executed: 2, plausible: 2, measured: "2.0.0 ran the DROP"),
        Case(engine: "DuckDB", sql: semicolonInBackticks, executed: 2, plausible: 2, measured: "2.0.0, two statements"),

        Case(engine: "SurrealDB", sql: escapedBacktick, executed: 2, plausible: 2, measured: "\\` escapes, per its lexer"),
        Case(engine: "MySQL", sql: escapedBacktick, executed: 1, plausible: 1, measured: "a backslash is literal"),
        Case(
            engine: "SurrealDB",
            sql: literalBackslashInBackticks,
            executed: 1,
            plausible: 2,
            measured: "\\` escapes, 2 if a backslash is literal"
        ),
    ]

    @Test(arguments: cases)
    func splitsWhereTheEngineSplits(_ corpus: Case) throws {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: corpus.engine, declared: nil, session: nil)
        let executed = SQLStatementScanner.executableStatements(in: corpus.sql, grammar: readings.execution).count
        let plausible = readings.distinct(for: corpus.sql).map { grammar in
            SQLStatementScanner.executableStatements(in: corpus.sql, grammar: grammar).count
        }.max()
        #expect(executed == corpus.executed)
        #expect(plausible == corpus.plausible)
    }

    @Test("A PostgreSQL fork nobody measured is counted with and without the E'' continuation", arguments: [
        "KingbaseES", "Redshift",
    ])
    func unmeasuredForkReadsTheContinuationBothWays(engine: String) {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: engine, declared: nil, session: nil)
        for sql in [Self.continuedEscapeString, Self.escapeStringThenPlain] {
            let counts = readings.distinct(for: sql).map { grammar in
                SQLStatementScanner.executableStatements(in: sql, grammar: grammar).count
            }
            #expect(counts.max() == 2, "\(sql)")
        }
    }

    @Test("An engine TablePro does not know is counted under every grammar it does know")
    func unknownEngineTakesTheHighestCount() {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: "Nonesuch", declared: nil, session: nil)
        for sql in [Self.backslash, Self.nestedComment, Self.bracket, Self.dollar, Self.hashComment] {
            let counts = readings.distinct(for: sql).map { grammar in
                SQLStatementScanner.executableStatements(in: sql, grammar: grammar).count
            }
            #expect((counts.max() ?? 0) > 1, "\(sql)")
        }
    }
}
