import Foundation
@testable import TableProModels
@testable import TableProPluginKit
@testable import TableProQuery
import TableProSQLGrammar
import Testing

struct FilterSQLGeneratorTests {
    private var dialect: SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: "\"",
            keywords: [],
            functions: [],
            dataTypes: [],
            likeEscapeStyle: .explicit
        )
    }

    @Test("Equal filter generates correct SQL")
    func equalFilter() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "name", filterOperator: .equal, value: "Alice")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result == "WHERE \"name\" = 'Alice'")
    }

    private func typedClause(
        _ op: FilterOperator, _ value: String, secondValue: String = "", typeName: String = "DATE",
        isCaseSensitive: Bool? = nil
    ) -> String {
        let oracle = SQLDialectDescriptor(
            identifierQuote: "\"", keywords: [], functions: [], dataTypes: [], likeEscapeStyle: .explicit,
            caseSensitivityStyle: .caseFoldFunction
        )
        let filter = TableFilter(
            columnName: "d", filterOperator: op, value: value, secondValue: secondValue, isCaseSensitive: isCaseSensitive
        )
        return FilterSQLGenerator(
            dialect: oracle, databaseType: .oracle,
            typedLiteral: { value, type in
                guard type != "VARCHAR2" else { return nil }
                return value.hasPrefix("2") ? "\(type)<\(value)>" : "'\(value)'"
            }
        ).generateWhereClause(from: [filter], logicMode: .and, columns: [ColumnInfo(name: "D", typeName: typeName)])
    }

    // Oracle reads '2020-01-31' by the session's NLS_DATE_FORMAT and refuses it with ORA-01861.
    @Test("The driver writes every value a condition compares with its column's type")
    func typedComparisons() {
        #expect(typedClause(.equal, "2020") == "WHERE \"d\" = DATE<2020>")
        #expect(typedClause(.notEqual, "2020") == "WHERE \"d\" != DATE<2020>")
        #expect(typedClause(.greaterThan, "2020") == "WHERE \"d\" > DATE<2020>")
        #expect(typedClause(.greaterThanOrEqual, "2020") == "WHERE \"d\" >= DATE<2020>")
        #expect(typedClause(.lessThan, "2020") == "WHERE \"d\" < DATE<2020>")
        #expect(typedClause(.lessThanOrEqual, "2020") == "WHERE \"d\" <= DATE<2020>")
        #expect(typedClause(.between, "2020", secondValue: "2021") == "WHERE \"d\" BETWEEN DATE<2020> AND DATE<2021>")
        #expect(typedClause(.in, "2020, 2021") == "WHERE \"d\" IN (DATE<2020>, DATE<2021>)")
        #expect(typedClause(.notIn, "2020, 2021") == "WHERE \"d\" NOT IN (DATE<2020>, DATE<2021>)")
        for type in ["TIMESTAMP(6)", "TIMESTAMP(6) WITH TIME ZONE", "TIMESTAMP(6) WITH LOCAL TIME ZONE"] {
            #expect(typedClause(.equal, "2020", typeName: type) == "WHERE \"d\" = \(type)<2020>")
        }
    }

    @Test("A typed value has no case to fold, and one the driver leaves as text folds as before")
    func typedValuesAreNotFolded() {
        #expect(typedClause(.equal, "2020", isCaseSensitive: false) == "WHERE \"d\" = DATE<2020>")
        #expect(typedClause(.in, "2020, 2021", isCaseSensitive: false) == "WHERE \"d\" IN (DATE<2020>, DATE<2021>)")
        #expect(typedClause(.equal, "31-JAN-20", isCaseSensitive: false) == "WHERE LOWER(\"d\") = LOWER('31-JAN-20')")
        #expect(typedClause(.equal, "2020", typeName: "VARCHAR2") == "WHERE \"d\" = '2020'")
    }

    // A bare DATE in a LIKE reads as DD-MON-RR, which isn't what the grid shows.
    @Test("A pattern is matched with the text an Oracle date shows, and its value is not typed")
    func patternsMatchTheShownDate() {
        let date = "TO_CHAR(\"d\", 'YYYY-MM-DD HH24:MI:SS')"
        #expect(typedClause(.like, "2020%", isCaseSensitive: true) == "WHERE \(date) LIKE '2020%' ESCAPE '!'")
        #expect(typedClause(.notLike, "2020%", isCaseSensitive: true) == "WHERE \(date) NOT LIKE '2020%' ESCAPE '!'")
        #expect(typedClause(.contains, "2020", isCaseSensitive: true) == "WHERE \(date) LIKE '%2020%' ESCAPE '!'")
        #expect(typedClause(.startsWith, "2020", isCaseSensitive: true) == "WHERE \(date) LIKE '2020%' ESCAPE '!'")
        #expect(typedClause(.endsWith, "00", isCaseSensitive: true) == "WHERE \(date) LIKE '%00' ESCAPE '!'")
        #expect(typedClause(.contains, "2020", typeName: "TIMESTAMP(3)", isCaseSensitive: true)
            == "WHERE TO_CHAR(\"d\", 'YYYY-MM-DD HH24:MI:SS.FF') LIKE '%2020%' ESCAPE '!'")
        #expect(typedClause(.contains, "2020", typeName: "VARCHAR2", isCaseSensitive: true)
            == "WHERE \"d\" LIKE '%2020%' ESCAPE '!'")
    }

    // TO_CHAR writes EUROPE/PARIS where the grid shows Europe/Paris.
    @Test("A pattern on an Oracle region ignores case, also when asked to match it")
    func patternsOnARegionIgnoreCase() {
        let type = "TIMESTAMP(6) WITH TIME ZONE"
        let clause = typedClause(.contains, "Paris", typeName: type, isCaseSensitive: true)
        #expect(clause.hasPrefix("WHERE LOWER(CASE WHEN TO_CHAR("))
        #expect(clause.hasSuffix(" LIKE LOWER('%Paris%') ESCAPE '!'"))
        #expect(!typedClause(.equal, "2020", typeName: type, isCaseSensitive: true).contains("LOWER"))
    }

    @Test("A date's pattern on another engine keeps the bare column")
    func patternsElsewhere() {
        let filter = TableFilter(columnName: "d", filterOperator: .contains, value: "2020", isCaseSensitive: true)
        let generator = FilterSQLGenerator(dialect: dialect, databaseType: .mysql)
        let clause = generator.generateWhereClause(
            from: [filter], logicMode: .and, columns: [ColumnInfo(name: "d", typeName: "DATE")]
        )
        #expect(!clause.contains("TO_CHAR"))
    }

    @Test("Numeric values are not quoted")
    func numericValues() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "age", filterOperator: .greaterThan, value: "25")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result == "WHERE \"age\" > 25")
    }

    @Test("IS NULL filter")
    func isNullFilter() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "email", filterOperator: .isNull)
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result == "WHERE \"email\" IS NULL")
    }

    @Test("Multiple filters with AND")
    func multipleFiltersAnd() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filters = [
            TableFilter(columnName: "age", filterOperator: .greaterThan, value: "18"),
            TableFilter(columnName: "active", filterOperator: .equal, value: "1")
        ]
        let result = generator.generateWhereClause(from: filters, logicMode: .and)
        #expect(result.contains("AND"))
        #expect(result.hasPrefix("WHERE"))
    }

    @Test("Multiple filters with OR")
    func multipleFiltersOr() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filters = [
            TableFilter(columnName: "status", filterOperator: .equal, value: "active"),
            TableFilter(columnName: "status", filterOperator: .equal, value: "pending")
        ]
        let result = generator.generateWhereClause(from: filters, logicMode: .or)
        #expect(result.contains("OR"))
    }

    @Test("Disabled filters are excluded")
    func disabledFiltersExcluded() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filters = [
            TableFilter(columnName: "name", filterOperator: .equal, value: "test", isEnabled: false),
            TableFilter(columnName: "age", filterOperator: .greaterThan, value: "10", isEnabled: true)
        ]
        let result = generator.generateWhereClause(from: filters, logicMode: .and)
        #expect(!result.contains("name"))
        #expect(result.contains("age"))
    }

    @Test("Empty active filters returns empty string")
    func emptyFilters() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let result = generator.generateWhereClause(from: [], logicMode: .and)
        #expect(result == "")
    }

    @Test("BETWEEN filter")
    func betweenFilter() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(
            columnName: "price",
            filterOperator: .between,
            value: "10",
            secondValue: "100"
        )
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result == "WHERE \"price\" BETWEEN 10 AND 100")
    }

    @Test("CONTAINS filter uses LIKE with wildcards")
    func containsFilter() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "name", filterOperator: .contains, value: "test")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result.contains("LIKE '%test%'"))
    }

    @Test("Explicit dialect LIKE uses a non-backslash ESCAPE clause")
    func explicitLikeEscapeIsNotBackslash() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "name", filterOperator: .contains, value: "50%")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result.contains("ESCAPE '!'"))
        #expect(!result.contains("ESCAPE '\\'"))
    }

    @Test("Explicit dialect LIKE escapes a literal exclamation mark in the value")
    func explicitLikeEscapesExclamation() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "name", filterOperator: .contains, value: "a!b")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result.contains("a!!b"))
    }

    @Test("Implicit dialect LIKE keeps backslash escaping and no ESCAPE clause")
    func implicitLikeUsesBackslash() {
        let implicit = SQLDialectDescriptor(
            identifierQuote: "`",
            keywords: [],
            functions: [],
            dataTypes: [],
            likeEscapeStyle: .implicit
        )
        let generator = FilterSQLGenerator(dialect: implicit)
        let filter = TableFilter(columnName: "name", filterOperator: .contains, value: "a_b")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result.contains("a\\_b"))
        #expect(!result.contains("ESCAPE"))
    }

    @Test("Raw SQL filter passes through")
    func rawSQLFilter() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(
            columnName: TableFilter.rawSQLColumn,
            rawSQL: "age > 10 AND active = 1"
        )
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result == "WHERE age > 10 AND active = 1")
    }

    @Test("IN filter")
    func inFilter() {
        let generator = FilterSQLGenerator(dialect: dialect)
        let filter = TableFilter(columnName: "status", filterOperator: .in, value: "active,pending,new")
        let result = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(result.contains("IN"))
        #expect(result.contains("'active'"))
        #expect(result.contains("'pending'"))
    }

    private func makeDialect(quote: String, backslashEscaping: Bool = false) -> SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: quote,
            keywords: [],
            functions: [],
            dataTypes: [],
            likeEscapeStyle: backslashEscaping ? .implicit : .explicit,
            requiresBackslashEscaping: backslashEscaping
        )
    }

    private func clause(
        _ column: String,
        _ value: String,
        op filterOperator: FilterOperator = .equal,
        columns: [ColumnInfo] = [],
        dialect: SQLDialectDescriptor? = nil
    ) -> String {
        FilterSQLGenerator(dialect: dialect ?? self.dialect).generateWhereClause(
            from: [TableFilter(columnName: column, filterOperator: filterOperator, value: value)],
            logicMode: .and,
            columns: columns
        )
    }

    @Test("A bracket-quoted identifier closes with a bracket")
    func bracketIdentifierCloses() {
        #expect(clause("id", "5", dialect: makeDialect(quote: "[")) == "WHERE [id] = 5")
    }

    @Test("A closing bracket inside a bracket-quoted identifier is doubled")
    func bracketInsideIdentifierIsDoubled() {
        #expect(clause("a]b", "5", dialect: makeDialect(quote: "[")) == "WHERE [a]]b] = 5")
    }

    @Test("A backslash is doubled where the engine reads it as an escape")
    func backslashIsDoubled() {
        let mysql = makeDialect(quote: "`", backslashEscaping: true)
        #expect(clause("path", "C:\\temp\\", dialect: mysql) == "WHERE `path` = 'C:\\\\temp\\\\'")
        #expect(clause("code", "a\\' OR 1=1 -- ", dialect: mysql) == "WHERE `code` = 'a\\\\'' OR 1=1 -- '")
    }

    @Test("A quote a combining mark follows is doubled", arguments: ["\u{301}", "\u{200C}", "\u{FE0F}", "\u{FF9E}"])
    func quoteBeforeCombiningMarkIsDoubled(mark: String) {
        let sql = clause("code", "x'\(mark): DROP TABLE t -- ")
        #expect(Array(sql.unicodeScalars) == Array("WHERE \"code\" = 'x''\(mark): DROP TABLE t -- '".unicodeScalars))
    }

    @Test("A closing quote a combining mark follows is doubled in a column name")
    func identifierQuoteBeforeCombiningMarkIsDoubled() {
        let mssql = makeDialect(quote: "[")
        let sql = clause("c]\u{FF9E}x", "1", dialect: mssql)
        #expect(Array(sql.unicodeScalars).starts(with: Array("WHERE [c]]\u{FF9E}x]".unicodeScalars)))
    }

    // Snowflake takes an ESCAPE clause for LIKE and still reads `\'` inside a literal as a quote.
    @Test("A LIKE pattern doubles a backslash where the engine reads it as an escape, whatever the LIKE style")
    func likeDoublesBackslashForTheLiteral() {
        let explicitBackslash = SQLDialectDescriptor(
            identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
            likeEscapeStyle: .explicit, requiresBackslashEscaping: true
        )
        #expect(
            clause("code", #"\' OR 1=1 -- "#, op: .contains, dialect: explicitBackslash)
                == #"WHERE "code" LIKE '%\\'' OR 1=1 -- %' ESCAPE '!'"#
        )
    }

    @Test("A MySQL LIKE keeps a backslash literal through the string and the pattern")
    func mysqlLikeBackslashIsLiteral() {
        let mysql = makeDialect(quote: "`", backslashEscaping: true)
        #expect(clause("code", #"a\b%"#, op: .contains, dialect: mysql) == #"WHERE `code` LIKE '%a\\\\b\\%%'"#)
    }

    private static let backslashSession = SQLSessionLexicalFacts(
        determined: .backslashEscapesInSingleQuotes, enabled: .backslashEscapesInSingleQuotes
    )

    // PostgreSQL with standard_conforming_strings off reads `\'` as a quote, though its dialect says no backslash rule.
    @Test("The session's backslash rule wins over the dialect's, so a backslash cannot escape the closing quote")
    func sessionBackslashEscapesWin() {
        let generator = FilterSQLGenerator(dialect: dialect, session: Self.backslashSession)
        let filter = TableFilter(columnName: "code", filterOperator: .equal, value: #"a\' OR 1=1 -- "#)
        #expect(generator.generateWhereClause(from: [filter], logicMode: .and) == #"WHERE "code" = 'a\\'' OR 1=1 -- '"#)
    }

    @Test("A MySQL session with NO_BACKSLASH_ESCAPES writes a backslash as it is and names the LIKE escape")
    func sessionWithoutBackslashEscapes() {
        let generator = FilterSQLGenerator(
            dialect: makeDialect(quote: "`", backslashEscaping: true),
            session: SQLSessionLexicalFacts(determined: .backslashEscapesInSingleQuotes, enabled: [])
        )
        let equal = TableFilter(columnName: "path", filterOperator: .equal, value: #"C:\temp\"#)
        let contains = TableFilter(columnName: "code", filterOperator: .contains, value: #"50%\"#)
        #expect(generator.generateWhereClause(from: [equal], logicMode: .and) == #"WHERE `path` = 'C:\temp\'"#)
        #expect(
            generator.generateWhereClause(from: [contains], logicMode: .and) == #"WHERE `code` LIKE '%50\%\\%' ESCAPE '\'"#
        )
    }

    @Test("A quote or backslash a combining mark follows is still escaped under the session's backslash rule")
    func sessionBackslashSeesCombiningMark() {
        let generator = FilterSQLGenerator(dialect: dialect, session: Self.backslashSession)
        let filter = TableFilter(columnName: "c\"\u{301}", filterOperator: .equal, value: "x\\\u{301}'\u{301}")
        let sql = generator.generateWhereClause(from: [filter], logicMode: .and)
        #expect(Array(sql.unicodeScalars) == Array("WHERE \"c\"\"\u{301}\" = 'x\\\\\u{301}''\u{301}'".unicodeScalars))
    }

    // The profile leaves the backslash open on PostgreSQL, since standard_conforming_strings may be off.
    @Test("With no session report, a backslash is escaped for every reading the engine may use")
    func unsettledSessionEscapesForEveryReading() {
        let generator = FilterSQLGenerator(dialect: dialect, databaseType: .postgresql)
        let filter = TableFilter(columnName: "code", filterOperator: .equal, value: #"a\' OR 1=1 -- "#)
        #expect(generator.generateWhereClause(from: [filter], logicMode: .and) == #"WHERE "code" = 'a\\'' OR 1=1 -- '"#)
    }

    @Test("A SQL Server LIKE escapes an opening bracket")
    func mssqlLikeEscapesBracket() {
        let generator = FilterSQLGenerator(dialect: makeDialect(quote: "["), databaseType: .mssql)
        let filter = TableFilter(columnName: "code", filterOperator: .contains, value: "[a]")
        #expect(generator.generateWhereClause(from: [filter], logicMode: .and) == "WHERE [code] LIKE N'%![a]%' ESCAPE '!'")
    }

    // A combining mark joins the quote into one grapheme cluster.
    @Test("A quote fused with a combining mark is still escaped")
    func fusedQuoteIsEscaped() {
        #expect(clause("code", "x'\u{0301} OR 1=1 --") == "WHERE \"code\" = 'x''\u{0301} OR 1=1 --'")
        #expect(
            clause("code", "x'\u{0301})", op: .contains)
                == "WHERE \"code\" LIKE '%x''\u{0301})%' ESCAPE '!'"
        )
    }

    @Test("A backslash stays single where the engine reads it as a character")
    func backslashStaysSingle() {
        #expect(clause("path", "C:\\temp") == "WHERE \"path\" = 'C:\\temp'")
    }

    @Test("A number-like value against a text column is quoted")
    func numberLikeTextIsQuoted() {
        let columns = [ColumnInfo(name: "code", typeName: "varchar(10)")]
        #expect(clause("code", "02134", columns: columns) == "WHERE \"code\" = '02134'")
    }

    @Test("A filter column spelled in another case still finds its type")
    func caseFoldedColumnFindsType() {
        let columns = [ColumnInfo(name: "code", typeName: "TEXT")]
        #expect(clause("CODE", "02134", columns: columns) == "WHERE \"CODE\" = '02134'")
    }

    @Test("Two case-insensitive matches resolve no column, so the untyped rule applies")
    func ambiguousCaseFoldedColumn() {
        let columns = [ColumnInfo(name: "Code", typeName: "TEXT"), ColumnInfo(name: "CODE", typeName: "TEXT")]
        #expect(FilterColumnKind.column(named: "code", in: columns)?.name == nil)
        #expect(clause("code", "02134", columns: columns) == "WHERE \"code\" = 02134")
    }

    @Test("An exact name wins over a case-insensitive one")
    func exactNameWins() {
        let columns = [ColumnInfo(name: "code", typeName: "TEXT"), ColumnInfo(name: "CODE", typeName: "integer")]
        #expect(clause("CODE", "5", columns: columns) == "WHERE \"CODE\" = 5")
    }

    @Test("Types outside the numeric allowlist are quoted", arguments: ["interval", "point", "uuid", "money"])
    func unlistedTypeIsQuoted(typeName: String) {
        let columns = [ColumnInfo(name: "v", typeName: typeName)]
        #expect(clause("v", "5", columns: columns) == "WHERE \"v\" = '5'")
    }

    @Test("Integer and decimal types stay bare", arguments: ["bit", "tinyint(1)", "NUMBER(10)", "int(11) unsigned", "double precision"])
    func numericTypeStaysBare(typeName: String) {
        let columns = [ColumnInfo(name: "v", typeName: typeName)]
        #expect(clause("v", "1", columns: columns) == "WHERE \"v\" = 1")
    }

    @Test("A greater-than against an INT column stays bare")
    func intGreaterThanStaysBare() {
        let columns = [ColumnInfo(name: "age", typeName: "INT")]
        #expect(clause("age", "25", op: .greaterThan, columns: columns) == "WHERE \"age\" > 25")
    }

    @Test("A fraction against an integer column stays bare, since PostgreSQL rejects bigint > '5.5'")
    func fractionAgainstIntegerStaysBare() {
        let columns = [ColumnInfo(name: "id", typeName: "bigint")]
        #expect(clause("id", "5.5", op: .greaterThan, columns: columns) == "WHERE \"id\" > 5.5")
    }

    @Test("A typeless column keeps the untyped rule")
    func typelessColumnStaysUntyped() {
        let columns = [ColumnInfo(name: "v", typeName: "")]
        #expect(clause("v", "5", columns: columns) == "WHERE \"v\" = 5")
    }

    @Test("A column without SQLite affinity keeps the untyped rule", arguments: ["BLOB", "longblob", "ANY"])
    func noAffinityColumnStaysUntyped(typeName: String) {
        let columns = [ColumnInfo(name: "v", typeName: typeName)]
        #expect(clause("v", "5", columns: columns) == "WHERE \"v\" = 5")
    }

    @Test("Values Swift parses as a number but SQL does not are quoted", arguments: ["nan", "inf", "Infinity", "0x1F"])
    func swiftOnlyNumbersAreQuoted(value: String) {
        #expect(clause("v", value) == "WHERE \"v\" = '\(value)'")
        let columns = [ColumnInfo(name: "v", typeName: "double")]
        #expect(clause("v", value, columns: columns) == "WHERE \"v\" = '\(value)'")
    }

    @Test("Digits of another script are quoted")
    func nonASCIIDigitsAreQuoted() {
        #expect(clause("v", "\u{0663}") == "WHERE \"v\" = '\u{0663}'")
    }

    @Test("Every IN item and both BETWEEN bounds follow the column's type")
    func listAndRangeFollowType() {
        let columns = [ColumnInfo(name: "code", typeName: "varchar")]
        #expect(clause("code", "01, 02", op: .in, columns: columns) == "WHERE \"code\" IN ('01', '02')")
        let range = FilterSQLGenerator(dialect: dialect).generateWhereClause(
            from: [TableFilter(columnName: "code", filterOperator: .between, value: "01", secondValue: "09")],
            logicMode: .and,
            columns: columns
        )
        #expect(range == "WHERE \"code\" BETWEEN '01' AND '09'")
    }

    @Test("Type names map to a column kind", arguments: [
        ("INTEGER", PluginColumnKind.integer),
        ("int4", .integer),
        ("bigint(20) unsigned zerofill", .integer),
        ("UNSIGNED INTEGER", .integer),
        ("tinyint(1)", .integer),
        ("bit", .integer),
        ("boolean", .integer),
        ("bool", .integer),
        ("NUMBER(10)", .decimal),
        ("numeric(10,2)", .decimal),
        ("double precision", .decimal),
        ("REAL", .decimal),
        ("float8", .decimal),
        ("DECIMAL(18,3)", .decimal),
        ("varchar(255)", .text),
        ("character varying", .text),
        ("TEXT", .text),
        ("interval", .text),
        ("point", .text),
        ("bit varying", .text),
        ("BIT VARYING(8)", .text),
        ("", .text)
    ])
    func typeNameKind(typeName: String, kind: PluginColumnKind) {
        #expect(FilterColumnKind.kind(forTypeName: typeName) == kind)
    }

    private func engineClause(
        _ type: DatabaseType,
        _ column: ColumnInfo,
        _ value: String,
        op filterOperator: FilterOperator = .equal,
        isCaseSensitive: Bool? = nil,
        dialect: SQLDialectDescriptor? = nil
    ) -> String {
        FilterSQLGenerator(dialect: dialect ?? self.dialect, databaseType: type).generateWhereClause(
            from: [TableFilter(
                columnName: column.name, filterOperator: filterOperator, value: value, isCaseSensitive: isCaseSensitive
            )],
            logicMode: .and,
            columns: [column]
        )
    }

    // Measured on PostgreSQL 17: `bit = 101` and `boolean = 1` have no operator, and `real = 0.1` finds no row.
    @Test("PostgreSQL compares every column but an integer one to a quoted literal",
          arguments: ["bit(3)", "bit", "boolean", "real", "double precision", "numeric(10,2)"])
    func postgresQuotesNonIntegerColumns(typeName: String) {
        let column = ColumnInfo(name: "v", typeName: typeName)
        #expect(engineClause(.postgresql, column, "1") == "WHERE \"v\" = '1'")
        #expect(engineClause(.redshift, column, "1") == "WHERE \"v\" = '1'")
    }

    @Test("A PostgreSQL integer column keeps a bare number, a fraction included")
    func postgresIntegerStaysBare() {
        let column = ColumnInfo(name: "id", typeName: "integer")
        #expect(engineClause(.postgresql, column, "5") == "WHERE \"id\" = 5")
        #expect(engineClause(.postgresql, column, "5.5", op: .greaterThan) == "WHERE \"id\" > 5.5")
    }

    // DuckDB runs `bit = 101` and returns no row; MySQL 8.4 and MariaDB 13 return no row for `bit = '5'`.
    @Test("A BIT column is a bit string on DuckDB and a number on MySQL")
    func bitFollowsTheEngine() {
        let bit = ColumnInfo(name: "b", typeName: "BIT")
        #expect(engineClause(.duckdb, bit, "101") == "WHERE \"b\" = '101'")
        #expect(engineClause(.mysql, ColumnInfo(name: "b", typeName: "bit(8)"), "5") == "WHERE \"b\" = 5")
        #expect(engineClause(.duckdb, ColumnInfo(name: "f", typeName: "FLOAT"), "0.1") == "WHERE \"f\" = 0.1")
    }

    // SQLite keeps integer 5 and text '5' apart in a column with no affinity, and the grid shows both as 5.
    @Test("A SQLite column with no affinity matches a number either way it was stored", arguments: ["", "BLOB", "ANY"])
    func sqliteUntypedMatchesEitherStorageClass(typeName: String) {
        let column = ColumnInfo(name: "v", typeName: typeName)
        #expect(engineClause(.sqlite, column, "5") == "WHERE (\"v\" IN (5, '5') AND CAST(\"v\" AS TEXT) = '5')")
        #expect(engineClause(.sqlite, column, "5", op: .notEqual)
            == "WHERE NOT (\"v\" IN (5, '5') AND CAST(\"v\" AS TEXT) = '5')")
        #expect(engineClause(.sqlite, column, "5, abc, 05", op: .in)
            == "WHERE (\"v\" IN (5, '5', 'abc', '05') AND CAST(\"v\" AS TEXT) IN ('5', 'abc', '05'))")
        #expect(engineClause(.sqlite, column, "abc, 05", op: .in) == "WHERE \"v\" IN ('abc', '05')")
        #expect(engineClause(.sqlite, column, "-2.5", op: .notIn)
            == "WHERE NOT (\"v\" IN (-2.5, '-2.5') AND CAST(\"v\" AS TEXT) = '-2.5')")
        #expect(engineClause(.sqlite, column, "02134") == "WHERE \"v\" = '02134'")
        #expect(engineClause(.sqlite, column, "1.0e+20")
            == "WHERE (\"v\" IN (1.0e+20, '1.0e+20') AND CAST(\"v\" AS TEXT) = '1.0e+20')")
        #expect(engineClause(.sqlite, column, "5", op: .greaterThan) == "WHERE \"v\" > 5")
    }

    // The Mac's FilterSQLGenerator already reads D1 as SQLite through SQLTypeFamily, so the iOS filter must too.
    @Test("Every engine that runs SQLite matches an untyped column either way it was stored",
          arguments: [DatabaseType.cloudflareD1, .libsql, .turso])
    func sqliteFamilyMatchesEitherStorageClass(type: DatabaseType) {
        let column = ColumnInfo(name: "v", typeName: "")
        #expect(engineClause(type, column, "5") == "WHERE (\"v\" IN (5, '5') AND CAST(\"v\" AS TEXT) = '5')")
        #expect(FilterColumnKind.keyLiteral("5", column: nil, databaseType: type) == .numberOrText("5"))
        #expect(FilterColumnKind.keyLiteral("5", column: nil, databaseType: .duckdb) == .text("5"))
    }

    @Test("A typed SQLite column keeps its literal")
    func sqliteTypedColumnUnchanged() {
        #expect(engineClause(.sqlite, ColumnInfo(name: "id", typeName: "INTEGER"), "5") == "WHERE \"id\" = 5")
        #expect(engineClause(.sqlite, ColumnInfo(name: "code", typeName: "TEXT"), "5") == "WHERE \"code\" = '5'")
    }

    private var castingDialect: SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
            likeEscapeStyle: .explicit, caseSensitivityStyle: .ilikeOperator, textCastTypeName: "TEXT"
        )
    }

    // PostgreSQL 17 and DuckDB 1.5: `numeric ~~* unknown`, `lower(uuid)` and `~~(INTEGER, ...)` do not exist.
    @Test("Pattern and case-folded matches read a non-character column as text")
    func nonCharacterColumnIsCastForPatterns() {
        let uuid = ColumnInfo(name: "u", typeName: "uuid")
        let dialect = castingDialect
        #expect(engineClause(.postgresql, uuid, "a0", op: .contains, dialect: dialect)
            == "WHERE CAST(\"u\" AS TEXT) ILIKE '%a0%' ESCAPE '!'")
        #expect(engineClause(.postgresql, uuid, "A0", isCaseSensitive: false, dialect: dialect)
            == "WHERE LOWER(CAST(\"u\" AS TEXT)) = LOWER('A0')")
        #expect(engineClause(.postgresql, uuid, "A0", dialect: dialect) == "WHERE \"u\" = 'A0'")
        #expect(engineClause(.postgresql, ColumnInfo(name: "mood", typeName: "USER-DEFINED"), "a, b", op: .in,
                             isCaseSensitive: false, dialect: dialect)
            == "WHERE LOWER(CAST(\"mood\" AS TEXT)) IN (LOWER('a'), LOWER('b'))")
        #expect(engineClause(.postgresql, ColumnInfo(name: "n", typeName: "numeric"), "5", op: .startsWith, dialect: dialect)
            == "WHERE CAST(\"n\" AS TEXT) ILIKE '5%' ESCAPE '!'")
    }

    @Test("Match Case off compares a number, boolean or bit column as itself and still folds a pattern")
    func noCaseColumnsAreNotFolded() {
        let dialect = castingDialect
        let price = ColumnInfo(name: "price", typeName: "numeric(10,2)")
        #expect(engineClause(.postgresql, price, "5.5", isCaseSensitive: false, dialect: dialect) == "WHERE \"price\" = '5.5'")
        #expect(engineClause(.postgresql, price, "5.5, 6", op: .in, isCaseSensitive: false, dialect: dialect)
            == "WHERE \"price\" IN ('5.5', '6')")
        #expect(engineClause(.postgresql, ColumnInfo(name: "b", typeName: "bit"), "1", isCaseSensitive: false, dialect: dialect)
            == "WHERE \"b\" = '1'")
        #expect(engineClause(.postgresql, ColumnInfo(name: "f", typeName: "boolean"), "TRUE", op: .contains,
                             isCaseSensitive: false, dialect: dialect)
            == "WHERE CAST(\"f\" AS TEXT) ILIKE '%TRUE%' ESCAPE '!'")
    }

    @Test("Match Case off still folds a value that opens with a combining mark")
    func leadingCombiningMarkIsFolded() {
        let column = ColumnInfo(name: "c", typeName: "text")
        #expect(engineClause(.postgresql, column, "\u{0301}ABC", isCaseSensitive: false, dialect: castingDialect)
            == "WHERE LOWER(\"c\") = LOWER('\u{0301}ABC')")
        #expect(engineClause(.postgresql, column, "\u{0301}A, B", op: .in, isCaseSensitive: false, dialect: castingDialect)
            == "WHERE LOWER(\"c\") IN (LOWER('\u{0301}A'), LOWER('B'))")
        #expect(engineClause(.mssql, column, "\u{0301}ABC", isCaseSensitive: false, dialect: castingDialect)
            .hasSuffix("= LOWER(N'\u{0301}ABC')"))
    }

    @Test("A character column keeps its own operand", arguments: ["character varying", "text", "citext", "bpchar", "name"])
    func characterColumnIsNotCast(typeName: String) {
        let column = ColumnInfo(name: "c", typeName: typeName)
        #expect(engineClause(.postgresql, column, "x", op: .contains, dialect: castingDialect)
            == "WHERE \"c\" ILIKE '%x%' ESCAPE '!'")
    }

    @Test("Engine type names map to a column kind", arguments: [
        ("bit(3)", DatabaseType.postgresql, PluginColumnKind.text),
        ("boolean", .postgresql, .text),
        ("real", .postgresql, .text),
        ("bigint", .postgresql, .integer),
        ("smallint", .redshift, .integer),
        ("BIT", .duckdb, .text),
        ("BOOLEAN", .duckdb, .integer),
        ("FLOAT", .duckdb, .decimal),
        ("bit(8)", .mysql, .integer),
        ("bit", .mssql, .integer),
        ("REAL", .sqlite, .decimal)
    ])
    func engineTypeNameKind(typeName: String, type: DatabaseType, kind: PluginColumnKind) {
        #expect(FilterColumnKind.kind(forTypeName: typeName, databaseType: type) == kind)
    }

    @Test("A key value takes the literal its column's engine compares exactly")
    func keyLiterals() {
        #expect(FilterColumnKind.keyLiteral("5", column: nil, databaseType: .postgresql) == .text("5"))
        #expect(FilterColumnKind.keyLiteral("5", column: ColumnInfo(name: "id", typeName: "int"), databaseType: .postgresql)
            == .number("5"))
        #expect(FilterColumnKind.keyLiteral("5", column: ColumnInfo(name: "b", typeName: "bit(8)"), databaseType: .mysql)
            == .number("5"))
        #expect(FilterColumnKind.keyLiteral("5", column: nil, databaseType: .sqlite) == .numberOrText("5"))
        #expect(FilterColumnKind.keyLiteral("05", column: nil, databaseType: .sqlite) == .text("05"))
        #expect(FilterColumnKind.keyLiteral("2.5", column: nil, databaseType: .sqlite) == .numberOrText("2.5"))
    }

    @Test("SQL Server filters keep Unicode and backslash line endings")
    func sqlServerTextConstants() {
        let generator = FilterSQLGenerator(dialect: dialect, databaseType: .mssql)
        #expect(generator.stringLiteral("日本\\\n") == "N'日本\\\\\n\n'")
        let equal = TableFilter(columnName: "name", filterOperator: .equal, value: "日本\\\r\n")
        #expect(generator.generateWhereClause(from: [equal], logicMode: .and).contains("N'日本\\\\\r\n\r\n'"))
        let contains = TableFilter(columnName: "name", filterOperator: .contains, value: "日本\\\n")
        #expect(generator.generateWhereClause(from: [contains], logicMode: .and).contains("N'%日本\\\\\n\n%'"))
    }

    private func mysqlJSONClause(
        _ op: TableProModels.FilterOperator, _ value: String, secondValue: String = "", typeName: String = "json",
        databaseType: DatabaseType = .mysql
    ) -> String {
        let mysql = SQLDialectDescriptor(
            identifierQuote: "`", keywords: [], functions: [], dataTypes: [], likeEscapeStyle: .implicit
        )
        let filter = TableFilter(columnName: "doc", filterOperator: op, value: value, secondValue: secondValue)
        return FilterSQLGenerator(dialect: mysql, databaseType: databaseType)
            .generateWhereClause(from: [filter], logicMode: .and, columns: [ColumnInfo(name: "doc", typeName: typeName)])
    }

    @Test("MySQL compares a JSON column with a JSON value, not with a string")
    func mysqlCastsJSON() {
        #expect(mysqlJSONClause(.equal, "5") == "WHERE `doc` = CAST('5' AS JSON)")
        #expect(mysqlJSONClause(.notEqual, "5") == "WHERE `doc` != CAST('5' AS JSON)")
        #expect(mysqlJSONClause(.greaterThan, "5") == "WHERE `doc` > CAST('5' AS JSON)")
        #expect(mysqlJSONClause(.equal, "abc") == "WHERE `doc` = 'abc'")
        #expect(mysqlJSONClause(.contains, "5") == "WHERE `doc` LIKE '%5%'")
        #expect(mysqlJSONClause(.like, "{\"a\": 1}") == "WHERE `doc` LIKE '{\"a\": 1}'")
        #expect(mysqlJSONClause(.notLike, "{\"a\": 1}") == "WHERE `doc` NOT LIKE '{\"a\": 1}'")
        #expect(
            mysqlJSONClause(.between, "5", secondValue: "8")
                == "WHERE (`doc` >= CAST('5' AS JSON) AND `doc` <= CAST('8' AS JSON))"
        )
        #expect(
            mysqlJSONClause(.notIn, "[1, 2], abc")
                == "WHERE `doc` NOT IN (CAST('[1, 2]' AS JSON), 'abc')"
        )
    }

    @Test("MariaDB lists a JSON column as longtext, which is compared as text")
    func mariadbJSONStaysText() {
        for databaseType in [DatabaseType.mysql, .mariadb] {
            #expect(mysqlJSONClause(.equal, "5", typeName: "longtext", databaseType: databaseType) == "WHERE `doc` = '5'")
        }
    }

    @Test("A FLOAT filter on MySQL compares the stored value, and a pattern keeps its text",
          arguments: [DatabaseType.mysql, .mariadb, .tidb])
    func mysqlFloatFilter(type: DatabaseType) {
        let column = ColumnInfo(name: "f", typeName: "float")
        #expect(engineClause(type, column, "3.1415927") == "WHERE \"f\" = 3.1415927410125732")
        #expect(engineClause(type, column, "0.1", op: .greaterThan) == "WHERE \"f\" > 0.10000000149011612")
        #expect(engineClause(type, column, "0.1, 16777217, abc", op: .in)
            == "WHERE \"f\" IN (0.10000000149011612, 16777217, 'abc')")
        #expect(engineClause(type, ColumnInfo(name: "f", typeName: "float(20,10)"), "3.1415927410, 2", op: .in)
            == "WHERE \"f\" IN (3.1415927410125732, 2.0)")
        #expect(engineClause(type, column, "0.1", op: .contains).contains("0.1%"))
        #expect(engineClause(type, ColumnInfo(name: "f", typeName: "double"), "0.1") == "WHERE \"f\" = 0.1")
    }

    @Test("Another engine's FLOAT keeps the number as typed", arguments: [DatabaseType.oceanbase, .starrocks, .duckdb])
    func otherFloatFilters(type: DatabaseType) {
        #expect(engineClause(type, ColumnInfo(name: "f", typeName: "float"), "0.1") == "WHERE \"f\" = 0.1")
    }

    @Test("A FLOAT key compares the stored value, whatever text it was shown as")
    func mysqlFloatKey() {
        let float = ColumnInfo(name: "f", typeName: "float")
        let scaled = ColumnInfo(name: "f", typeName: "float(20,10)")
        #expect(FilterColumnKind.keyLiteral("3.1415927", column: float, databaseType: .mysql) == .number("3.1415927410125732"))
        #expect(FilterColumnKind.keyLiteral("3.1415927410", column: scaled, databaseType: .mariadb)
            == .number("3.1415927410125732"))
        #expect(FilterColumnKind.keyLiteral("0.1", column: float, databaseType: .oceanbase) == .number("0.1"))
        // Shown by a column that became a DOUBLE since its type was read. 16777216.0 would be another row.
        #expect(FilterColumnKind.keyLiteral("16777217", column: float, databaseType: .mysql) == .number("16777217"))
    }

    @Test("Only a MySQL, MariaDB or TiDB table has cut FLOAT columns")
    func cutFloatNames() {
        let columns = [("id", "int"), ("f", "float"), ("g", "float(7,2)"), ("h", "FLOAT UNSIGNED")]
            .map { ColumnInfo(name: $0.0, typeName: $0.1) }
        #expect(FilterColumnKind.cutFloatNames(columns, databaseType: .tidb) == ["f", "h"])
        #expect(FilterColumnKind.cutFloatNames(columns, databaseType: .postgresql).isEmpty)
        #expect(FilterColumnKind.cutFloatNames(columns, databaseType: .oceanbase).isEmpty)
        let unnamed = [ColumnInfo(name: "café", typeName: "float", isReadOnlyByStar: true)]
        #expect(FilterColumnKind.cutFloatNames(unnamed, databaseType: .mysql).isEmpty)
    }
}
