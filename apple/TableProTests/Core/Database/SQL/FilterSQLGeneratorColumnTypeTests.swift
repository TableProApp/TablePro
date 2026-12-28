//
//  FilterSQLGeneratorColumnTypeTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing
@testable import TablePro

struct FilterSQLGeneratorColumnTypeTests {

    private static let mysqlDialect = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private static let postgresqlDialect = SQLDialectDescriptor(
        identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .tilde, booleanLiteralStyle: .truefalse,
        likeEscapeStyle: .explicit, paginationStyle: .limit
    )

    private static func generator(
        columns: [String],
        types: [ColumnType],
        dialect: SQLDialectDescriptor = mysqlDialect
    ) -> FilterSQLGenerator {
        FilterSQLGenerator(dialect: dialect, columns: columns, columnTypes: types)
    }

    private static func condition(
        column: String,
        type: ColumnType?,
        op: FilterOperator = .equal,
        value: String,
        secondValue: String? = nil,
        dialect: SQLDialectDescriptor = mysqlDialect
    ) -> String? {
        let generator = FilterSQLGenerator(
            dialect: dialect,
            columns: type == nil ? [] : [column],
            columnTypes: type.map { [$0] } ?? []
        )
        let filter = TestFixtures.makeTableFilter(
            column: column, op: op, value: value, secondValue: secondValue
        )
        return generator.generateCondition(from: filter)
    }

    @Test("A numeric-looking value on a text column is quoted")
    func textColumnQuotesNumericShapedValue() {
        let result = Self.condition(column: "code", type: .text(rawType: "VARCHAR(20)"), value: "68")
        #expect(result == "`code` = '68'")
    }

    @Test("A numeric-looking value on an integer column stays unquoted")
    func integerColumnKeepsNumericUnquoted() {
        let result = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "68")
        #expect(result == "`id` = 68")
    }

    @Test("A non-numeric value on an integer column is quoted")
    func integerColumnQuotesNonNumericValue() {
        let result = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "68a")
        #expect(result == "`id` = '68a'")
    }

    @Test("Scientific notation is unquoted on a decimal column and quoted on an integer column")
    func decimalColumnAcceptsScientificNotation() {
        let decimal = Self.condition(column: "amount", type: .decimal(rawType: "DECIMAL"), value: "1e5")
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "1e5")
        #expect(decimal == "`amount` = 1e5")
        #expect(integer == "`id` = '1e5'")
    }

    @Test("An enum column quotes a numeric-looking value so it never matches by ordinal")
    func enumColumnQuotesNumericShapedValue() {
        let result = Self.condition(
            column: "status", type: .enumType(rawType: "ENUM", values: ["draft", "1"]), value: "1"
        )
        #expect(result == "`status` = '1'")
    }

    @Test("A boolean column maps synonyms to the dialect boolean literal")
    func booleanColumnMapsSynonyms() {
        let numericStyle = Self.condition(column: "active", type: .boolean(rawType: "TINYINT(1)"), value: "yes")
        let wordStyle = Self.condition(
            column: "active", type: .boolean(rawType: "BOOLEAN"), value: "on", dialect: Self.postgresqlDialect
        )
        #expect(numericStyle == "`active` = 1")
        #expect(wordStyle == "\"active\" = TRUE")
    }

    @Test("TRUE on a non-boolean column is a quoted string, not a boolean literal")
    func trueLiteralOnNonBooleanColumnIsQuoted() {
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), value: "TRUE")
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "TRUE")
        #expect(text == "`code` = 'TRUE'")
        #expect(integer == "`id` = 'TRUE'")
    }

    @Test("NULL typed into a text column filters for the literal text")
    func nullLiteralOnTextColumnIsNotPromoted() {
        let result = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), value: "NULL")
        #expect(result == "`code` = 'NULL'")
    }

    @Test("NULL typed into a non-text column still becomes IS NULL")
    func nullLiteralOnNonTextColumnIsPromoted() {
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "NULL")
        let notEqual = Self.condition(
            column: "id", type: .integer(rawType: "INT"), op: .notEqual, value: "null"
        )
        #expect(integer == "`id` IS NULL")
        #expect(notEqual == "`id` IS NOT NULL")
    }

    @Test("An unknown column type keeps the legacy shape heuristic")
    func unknownColumnTypeFallsBackToShapeHeuristic() {
        let numeric = Self.condition(column: "age", type: nil, value: "42")
        let null = Self.condition(column: "age", type: nil, value: "NULL")
        let boolean = Self.condition(column: "age", type: nil, value: "TRUE")
        #expect(numeric == "`age` = 42")
        #expect(null == "`age` IS NULL")
        #expect(boolean == "`age` = 1")
    }

    @Test("A filter on a column missing from the result set falls back to the shape heuristic")
    func unmappedColumnFallsBackToShapeHeuristic() {
        let generator = Self.generator(columns: ["id"], types: [.integer(rawType: "INT")])
        let filter = TestFixtures.makeTableFilter(column: "code", op: .equal, value: "68")
        #expect(generator.generateCondition(from: filter) == "`code` = 68")
    }

    @Test("Comparison operators use the column type")
    func comparisonOperatorsUseColumnType() {
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), op: .greaterThan, value: "68")
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), op: .lessOrEqual, value: "68")
        #expect(text == "`code` > '68'")
        #expect(integer == "`id` <= 68")
    }

    @Test("BETWEEN applies the column type to both bounds")
    func betweenUsesColumnTypeForBothBounds() {
        let result = Self.condition(
            column: "code", type: .text(rawType: "VARCHAR"), op: .between, value: "10", secondValue: "68"
        )
        #expect(result == "`code` BETWEEN '10' AND '68'")
    }

    @Test("IN quotes each element by the column type")
    func inListQuotesEachElementByColumnType() {
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), op: .inList, value: "68, 70")
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), op: .inList, value: "68, 70")
        #expect(text == "`code` IN ('68', '70')")
        #expect(integer == "`id` IN (68, 70)")
    }

    @Test("IN keeps a literal NULL string on a text column")
    func inListKeepsLiteralNullOnTextColumn() {
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), op: .inList, value: "68, NULL")
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), op: .inList, value: "68, NULL")
        #expect(text == "`code` IN ('68', 'NULL')")
        #expect(integer == "(`id` IN (68) OR `id` IS NULL)")
    }

    @Test("IS EMPTY drops the empty string comparison on a non-text column")
    func isEmptyDropsEmptyStringComparisonOnNonTextColumn() {
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), op: .isEmpty, value: "")
        let notEmpty = Self.condition(column: "id", type: .integer(rawType: "INT"), op: .isNotEmpty, value: "")
        #expect(integer == "`id` IS NULL")
        #expect(notEmpty == "`id` IS NOT NULL")
    }

    @Test("IS EMPTY keeps the empty string comparison on a text column and when the type is unknown")
    func isEmptyKeepsEmptyStringComparisonOnTextColumn() {
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), op: .isEmpty, value: "")
        let unknown = Self.condition(column: "code", type: nil, op: .isEmpty, value: "")
        #expect(text == "(`code` IS NULL OR `code` = '')")
        #expect(unknown == "(`code` IS NULL OR `code` = '')")
    }

    @Test("A quoted value on a text column still escapes single quotes")
    func textColumnEscapesQuotes() {
        let result = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), value: "O'Brien")
        #expect(result == "`code` = 'O''Brien'")
    }

    @Test("Leading zeros stay unquoted on an integer column and quoted on a text column")
    func leadingZerosFollowColumnType() {
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "0068")
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), value: "0068")
        #expect(integer == "`id` = 0068")
        #expect(text == "`code` = '0068'")
    }

    @Test("A date column quotes a numeric-looking value")
    func dateColumnQuotesNumericShapedValue() {
        let result = Self.condition(column: "created_at", type: .timestamp(rawType: "TIMESTAMP"), value: "2026")
        #expect(result == "`created_at` = '2026'")
    }

    @Test("The first column wins when a result set repeats a column name")
    func duplicateColumnNamesResolveToTheFirst() {
        let generator = Self.generator(
            columns: ["code", "code"], types: [.text(rawType: "VARCHAR"), .integer(rawType: "INT")]
        )
        let filter = TestFixtures.makeTableFilter(column: "code", op: .equal, value: "68")
        #expect(generator.generateCondition(from: filter) == "`code` = '68'")
    }

    @Test("A short columnTypes array does not misalign the remaining columns")
    func shortColumnTypesArrayDegradesGracefully() {
        let generator = Self.generator(columns: ["id", "code"], types: [.integer(rawType: "INT")])
        let idFilter = TestFixtures.makeTableFilter(column: "id", op: .equal, value: "68")
        let codeFilter = TestFixtures.makeTableFilter(column: "code", op: .equal, value: "68")
        #expect(generator.generateCondition(from: idFilter) == "`id` = 68")
        #expect(generator.generateCondition(from: codeFilter) == "`code` = 68")
    }

    @Test("Whitespace around a value is trimmed before the type decides quoting")
    func valueIsTrimmedBeforeQuoting() {
        let integer = Self.condition(column: "id", type: .integer(rawType: "INT"), value: "  68  ")
        let text = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), value: "  68  ")
        #expect(integer == "`id` = 68")
        #expect(text == "`code` = '68'")
    }

    @Test("LIKE operators always quote their pattern regardless of column type")
    func likeOperatorsAlwaysQuote() {
        let contains = Self.condition(column: "id", type: .integer(rawType: "INT"), op: .contains, value: "68")
        let startsWith = Self.condition(column: "code", type: .text(rawType: "VARCHAR"), op: .startsWith, value: "68")
        #expect(contains == "`id` LIKE '%68%'")
        #expect(startsWith == "`code` LIKE '68%'")
    }

    // MARK: - Text cast for pattern matching

    private static let castingPostgres = SQLDialectDescriptor(
        identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .tilde, booleanLiteralStyle: .truefalse,
        likeEscapeStyle: .explicit, paginationStyle: .limit,
        caseSensitivityStyle: .ilikeOperator, textCastTypeName: "TEXT"
    )

    private static func castingCondition(
        column: String,
        type: ColumnType?,
        op: FilterOperator,
        value: String,
        isCaseSensitive: Bool? = nil
    ) -> String? {
        let generator = FilterSQLGenerator(
            dialect: castingPostgres,
            columns: type == nil ? [] : [column],
            columnTypes: type.map { [$0] } ?? []
        )
        let filter = TableFilter(
            columnName: column, filterOperator: op, value: value, isCaseSensitive: isCaseSensitive
        )
        return generator.generateCondition(from: filter)
    }

    @Test("Contains on a uuid column is cast to text before ILIKE")
    func uuidContainsIsCastToText() {
        let result = Self.castingCondition(
            column: "id", type: .text(rawType: "uuid"), op: .contains, value: "ab"
        )
        #expect(result == "CAST(\"id\" AS TEXT) ILIKE '%ab%' ESCAPE '!'")
    }

    @Test("Contains on a character column is not cast")
    func varcharContainsKeepsTheColumn() {
        for rawType in ["varchar", "character varying(255)", "text", "bpchar", "citext", "name"] {
            let result = Self.castingCondition(
                column: "name", type: .text(rawType: rawType), op: .contains, value: "ab"
            )
            #expect(result == "\"name\" ILIKE '%ab%' ESCAPE '!'", "\(rawType)")
        }
    }

    @Test("Starts with on an integer column is cast to text")
    func integerStartsWithIsCastToText() {
        let result = Self.castingCondition(
            column: "id", type: .integer(rawType: "integer"), op: .startsWith, value: "68"
        )
        #expect(result == "CAST(\"id\" AS TEXT) ILIKE '68%' ESCAPE '!'")
    }

    @Test("Ignoring case on an enum folds the cast, matching case keeps the enum comparison")
    func enumEqualsFoldsOnlyTheCast() {
        let folded = Self.castingCondition(
            column: "status", type: .enumType(rawType: "ENUM(mood)", values: nil),
            op: .equal, value: "happy", isCaseSensitive: false
        )
        let exact = Self.castingCondition(
            column: "status", type: .enumType(rawType: "ENUM(mood)", values: nil),
            op: .equal, value: "happy"
        )
        #expect(folded == "LOWER(CAST(\"status\" AS TEXT)) = LOWER('happy')")
        #expect(exact == "\"status\" = 'happy'")
    }

    @Test("Regex on a timestamp column is cast to text")
    func timestampRegexIsCastToText() {
        let result = Self.castingCondition(
            column: "created_at", type: .timestamp(rawType: "timestamptz"), op: .regex, value: "^2024"
        )
        #expect(result == "CAST(\"created_at\" AS TEXT) ~ '^2024'")
    }

    @Test("Is empty on a uuid column compares the cast, on an array only null")
    func isEmptyCastsOrFallsBackToNull() {
        let uuid = Self.castingCondition(
            column: "id", type: .text(rawType: "uuid"), op: .isEmpty, value: ""
        )
        let array = Self.castingCondition(
            column: "tags", type: .array(rawType: "text[]", element: .text(rawType: "text")),
            op: .isEmpty, value: ""
        )
        #expect(uuid == "(\"id\" IS NULL OR CAST(\"id\" AS TEXT) = '')")
        #expect(array == "\"tags\" IS NULL")
    }

    @Test("Contains on an array column searches its text form")
    func arrayContainsIsCastToText() {
        let result = Self.castingCondition(
            column: "tags", type: .array(rawType: "text[]", element: .text(rawType: "text")),
            op: .contains, value: "red"
        )
        #expect(result == "CAST(\"tags\" AS TEXT) ILIKE '%red%' ESCAPE '!'")
    }

    @Test("In list ignoring case on a uuid column folds the cast")
    func uuidInListIgnoringCaseFoldsTheCast() {
        let result = Self.castingCondition(
            column: "id", type: .text(rawType: "uuid"), op: .inList, value: "a, b", isCaseSensitive: false
        )
        #expect(result == "LOWER(CAST(\"id\" AS TEXT)) IN (LOWER('a'), LOWER('b'))")
    }

    @Test("A column of unknown type is cast, because a cast is valid on every column")
    func unknownColumnTypeIsCast() {
        let result = Self.castingCondition(column: "id", type: nil, op: .contains, value: "ab")
        #expect(result == "CAST(\"id\" AS TEXT) ILIKE '%ab%' ESCAPE '!'")
    }

    @Test("In list ignoring case on an integer column keeps the numbers unfolded")
    func integerInListIgnoringCaseIsNotFolded() {
        let result = Self.castingCondition(
            column: "id", type: .integer(rawType: "integer"), op: .inList, value: "1, 2", isCaseSensitive: false
        )
        let mixed = Self.castingCondition(
            column: "id", type: .integer(rawType: "integer"), op: .inList, value: "1, x", isCaseSensitive: false
        )
        #expect(result == "\"id\" IN (1, 2)")
        #expect(mixed == "\"id\" IN (1, 'x')")
    }

    @Test("A dialect without a text cast type leaves a non-text column alone")
    func dialectWithoutCastTypeDoesNotCast() {
        let result = Self.condition(
            column: "id", type: .text(rawType: "uuid"), op: .contains, value: "ab",
            dialect: Self.postgresqlDialect
        )
        #expect(result == "\"id\" LIKE '%ab%' ESCAPE '!'")
    }

    // MARK: - Engine literals

    private static let sqliteDialect = SQLDialectDescriptor(
        identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
        booleanLiteralStyle: .numeric, likeEscapeStyle: .explicit, paginationStyle: .limit
    )

    private static func engineCondition(
        _ databaseType: DatabaseType,
        type: ColumnType?,
        op: FilterOperator = .equal,
        value: String,
        dialect: SQLDialectDescriptor
    ) -> String? {
        let generator = FilterSQLGenerator(
            dialect: dialect,
            columns: type == nil ? [] : ["v"],
            columnTypes: type.map { [$0] } ?? [],
            databaseType: databaseType
        )
        return generator.generateCondition(from: TableFilter(columnName: "v", filterOperator: op, value: value))
    }

    // Measured on PostgreSQL 17: `real = 0.1` finds no row and `real = '0.1'` finds it.
    @Test("A PostgreSQL decimal column compares a quoted value, an integer column a bare one")
    func postgresDecimalIsQuoted() {
        let real = Self.engineCondition(.postgresql, type: .decimal(rawType: "real"), value: "0.1", dialect: Self.postgresqlDialect)
        let integer = Self.engineCondition(.postgresql, type: .integer(rawType: "integer"), value: "5", dialect: Self.postgresqlDialect)
        #expect(real == "\"v\" = '0.1'")
        #expect(integer == "\"v\" = 5")
        #expect(Self.condition(column: "v", type: .decimal(rawType: "real"), value: "0.1", dialect: Self.postgresqlDialect)
            == "\"v\" = 0.1")
    }

    // MySQL 8.4 and MariaDB 13 find no row for `bit_col = '5'`; the grid shows a BIT as its decimal value.
    @Test("A MySQL BIT compares the number it holds bare")
    func mysqlBitIsBare() {
        let five = Self.engineCondition(.mysql, type: .boolean(rawType: "BIT"), value: "5", dialect: Self.mysqlDialect)
        let truth = Self.engineCondition(.mysql, type: .boolean(rawType: "BIT"), value: "true", dialect: Self.mysqlDialect)
        let tinyint = Self.engineCondition(.mysql, type: .boolean(rawType: "TINYINT(1)"), value: "5", dialect: Self.mysqlDialect)
        #expect(five == "`v` = 5")
        #expect(truth == "`v` = 1")
        #expect(tinyint == "`v` = '5'")
    }

    // Oracle's default NLS_DATE_FORMAT is DD-MON-RR, so a quoted ISO date fails with ORA-01861.
    @Test("An Oracle date or timestamp column compares an ANSI literal")
    func oracleTemporalLiterals() {
        let oracle = DatabaseType.oracle
        let date = Self.engineCondition(oracle, type: .date(rawType: "DATE"), value: "2024-02-29", dialect: Self.postgresqlDialect)
        let stamp = Self.engineCondition(
            oracle, type: .timestamp(rawType: "TIMESTAMP(6)"), value: "2024-02-29T13:45:10.5", dialect: Self.postgresqlDialect
        )
        let text = Self.engineCondition(oracle, type: .text(rawType: "VARCHAR2"), value: "2024-02-29", dialect: Self.postgresqlDialect)
        let other = Self.engineCondition(.postgresql, type: .date(rawType: "date"), value: "2024-02-29", dialect: Self.postgresqlDialect)
        #expect(date == "\"v\" = DATE '2024-02-29'")
        #expect(stamp == "\"v\" = TIMESTAMP '2024-02-29 13:45:10.5'")
        #expect(text == "\"v\" = '2024-02-29'")
        #expect(other == "\"v\" = '2024-02-29'")
    }

    @Test("An Oracle value with a zone compares a literal in that zone")
    func oracleZonedLiterals() {
        let zoned = ColumnType.timestamp(rawType: "TIMESTAMP(6) WITH TIME ZONE")
        let offset = Self.engineCondition(
            .oracle, type: zoned, value: "2024-02-29 13:45:10.500000+07:00", dialect: Self.postgresqlDialect
        )
        let region = Self.engineCondition(
            .oracle, type: zoned, value: "2024-02-29 13:45:10 Europe/Paris", dialect: Self.postgresqlDialect
        )
        let elsewhere = Self.engineCondition(
            .postgresql, type: .timestamp(rawType: "timestamptz"), value: "2024-02-29 13:45:10+07:00", dialect: Self.postgresqlDialect
        )
        #expect(offset == "\"v\" = TIMESTAMP '2024-02-29 13:45:10.500000 +07:00'")
        #expect(region == "\"v\" = TO_TIMESTAMP_TZ('2024-02-29 13:45:10 Europe/Paris', 'SYYYY-MM-DD HH24:MI:SS.FF TZR TZD')")
        #expect(elsewhere == "\"v\" = '2024-02-29 13:45:10+07:00'")
    }

    // A bare DATE in a LIKE reads as DD-MON-RR, which isn't what the grid shows. The Mac classifies a DATE as TIMESTAMP(0).
    @Test("An Oracle pattern matches the text the grid shows, and another engine's its bare column", arguments: [
        FilterOperator.contains, .notContains, .startsWith, .endsWith, .regex,
    ])
    func oraclePatternsMatchTheShownDate(op: FilterOperator) throws {
        func condition(_ engine: DatabaseType, _ rawType: String) throws -> String {
            try #require(Self.engineCondition(
                engine, type: .timestamp(rawType: rawType), op: op, value: "2024", dialect: Self.postgresqlDialect
            ))
        }
        #expect(try condition(.oracle, "TIMESTAMP(0)").contains("TO_CHAR(\"v\", 'YYYY-MM-DD HH24:MI:SS')"))
        #expect(try condition(.oracle, "TIMESTAMP(6)").contains("TO_CHAR(\"v\", 'YYYY-MM-DD HH24:MI:SS.FF')"))
        #expect(try !condition(.postgresql, "timestamp").contains("TO_CHAR"))
        #expect(try !condition(.dameng, "TIMESTAMP(6)").contains("TO_CHAR"))
    }

    // TO_CHAR writes EUROPE/PARIS where the grid shows Europe/Paris.
    @Test("A pattern on an Oracle region ignores case, also when asked to match it")
    func oracleRegionsIgnoreCase() throws {
        func condition(_ op: FilterOperator, _ rawType: String) throws -> String {
            let generator = FilterSQLGenerator(
                dialect: SQLDialectDescriptor(
                    identifierQuote: "\"", keywords: [], functions: [], dataTypes: [], regexSyntax: .regexpLike,
                    likeEscapeStyle: .explicit, caseSensitivityStyle: .caseFoldFunction
                ),
                columns: ["v"], columnTypes: [.timestamp(rawType: rawType)], databaseType: .oracle
            )
            let filter = TableFilter(columnName: "v", filterOperator: op, value: "Paris", isCaseSensitive: true)
            return try #require(generator.generateCondition(from: filter))
        }
        let zoned = "TIMESTAMP(6) WITH TIME ZONE"
        #expect(try condition(.contains, zoned).hasSuffix(" LIKE LOWER('%Paris%') ESCAPE '!'"))
        #expect(try condition(.regex, zoned).hasSuffix(", 'Paris', 'i')"))
        #expect(try !condition(.contains, "TIMESTAMP(6)").contains("LOWER"))
        #expect(try condition(.regex, "TIMESTAMP(6)").hasSuffix(", 'Paris')"))
    }

    @Test("A server search takes an Oracle date, which a pattern matches as shown, and no other engine's")
    func serverSearchOfADate() {
        func text(_ engine: DatabaseType) -> String? {
            FilterSQLGenerator.oracleTemporalText(
                "d", columnType: .timestamp(rawType: "TIMESTAMP(0)"), databaseType: engine
            )
        }
        #expect(text(.oracle) == "TO_CHAR(d, 'YYYY-MM-DD HH24:MI:SS')")
        #expect(text(.postgresql) == nil)
        #expect(FilterSQLGenerator.oracleTemporalText("n", columnType: .integer(rawType: "NUMBER"), databaseType: .oracle) == nil)
    }

    // T-SQL reads `[` as the start of a character class, so `a[bc]` matched `ab` and `ac`.
    @Test("A SQL Server pattern escapes the bracket, other engines leave it")
    func sqlServerEscapesBracket() {
        let mssql = Self.engineCondition(
            .mssql, type: .text(rawType: "nvarchar"), op: .contains, value: "a[bc]", dialect: Self.postgresqlDialect
        )
        let postgres = Self.engineCondition(
            .postgresql, type: .text(rawType: "text"), op: .contains, value: "a[bc]", dialect: Self.postgresqlDialect
        )
        #expect(mssql?.contains("'%a![bc]%'") == true)
        #expect(postgres?.contains("'%a[bc]%'") == true)
    }

    // '' is NULL on Oracle and on KingbaseES in Oracle mode, so `v != ''` found no row there. Measured on Oracle 23ai,
    // KingbaseES V9R1C10 in both modes and PostgreSQL 18: the length form returns what `= ''` returns on PostgreSQL.
    @Test(
        "Is empty and is not empty test the length where '' can read as NULL",
        arguments: [DatabaseType.kingbasees, .oracle]
    )
    func emptyFiltersTestTheLength(databaseType: DatabaseType) {
        let text = ColumnType.text(rawType: "text")
        let empty = Self.engineCondition(databaseType, type: text, op: .isEmpty, value: "", dialect: Self.postgresqlDialect)
        let notEmpty = Self.engineCondition(
            databaseType, type: text, op: .isNotEmpty, value: "", dialect: Self.postgresqlDialect
        )
        #expect(empty == "(\"v\" IS NULL OR LENGTH(\"v\") = 0)")
        #expect(notEmpty == "(\"v\" IS NOT NULL AND LENGTH(\"v\") > 0)")
    }

    @Test("The length form measures the text cast of a column of unknown type, and PostgreSQL and MySQL keep = ''")
    func emptyFiltersElsewhere() {
        let cast = Self.engineCondition(.kingbasees, type: nil, op: .isNotEmpty, value: "", dialect: Self.castingPostgres)
        let mysql = Self.engineCondition(
            .mysql, type: .text(rawType: "VARCHAR"), op: .isNotEmpty, value: "", dialect: Self.mysqlDialect
        )
        let integer = Self.engineCondition(
            .kingbasees, type: .integer(rawType: "integer"), op: .isNotEmpty, value: "", dialect: Self.postgresqlDialect
        )
        let postgreSQL = Self.engineCondition(
            .postgresql, type: .text(rawType: "text"), op: .isNotEmpty, value: "", dialect: Self.postgresqlDialect
        )
        #expect(cast == "(\"v\" IS NOT NULL AND LENGTH(CAST(\"v\" AS TEXT)) > 0)")
        #expect(mysql == "(`v` IS NOT NULL AND `v` != '')")
        #expect(postgreSQL == "(\"v\" IS NOT NULL AND \"v\" != '')")
        #expect(integer == "\"v\" IS NOT NULL")
    }

    @Test("A PostgreSQL bit read as a string of digits compares quoted")
    func postgresBitIsQuoted() {
        let type = ColumnTypeClassifier(family: .postgres).classify(rawTypeName: "bit")
        #expect(Self.engineCondition(.postgresql, type: type, value: "1", dialect: Self.postgresqlDialect) == "\"v\" = '1'")
    }

    // SQLite keeps integer 5 and text '5' apart in a column with no affinity, and the grid shows both as 5.
    @Test("A SQLite column with no affinity matches a number either way it was stored")
    func sqliteUntypedMatchesEitherStorageClass() {
        for type in [ColumnType.text(rawType: ""), .blob(rawType: "BLOB"), .text(rawType: "ANY"), nil] {
            #expect(Self.engineCondition(.sqlite, type: type, value: "5", dialect: Self.sqliteDialect)
                == "(\"v\" IN (5, '5') AND CAST(\"v\" AS TEXT) = '5')")
            #expect(Self.engineCondition(.sqlite, type: type, op: .notEqual, value: "5", dialect: Self.sqliteDialect)
                == "NOT (\"v\" IN (5, '5') AND CAST(\"v\" AS TEXT) = '5')")
            #expect(Self.engineCondition(.sqlite, type: type, op: .inList, value: "5, x", dialect: Self.sqliteDialect)
                == "(\"v\" IN (5, '5', 'x') AND CAST(\"v\" AS TEXT) IN ('5', 'x'))")
            #expect(Self.engineCondition(.sqlite, type: type, value: "0.10000000000000001", dialect: Self.sqliteDialect)
                == "(\"v\" IN (0.10000000000000001, '0.10000000000000001') AND CAST(\"v\" AS TEXT) = '0.10000000000000001')")
        }
        #expect(Self.engineCondition(.sqlite, type: .text(rawType: ""), value: "05", dialect: Self.sqliteDialect) == "\"v\" = '05'")
        #expect(Self.engineCondition(.sqlite, type: .integer(rawType: "INTEGER"), value: "5", dialect: Self.sqliteDialect)
            == "\"v\" = 5")
        #expect(Self.engineCondition(.mysql, type: .text(rawType: ""), value: "5", dialect: Self.mysqlDialect) == "`v` = '5'")
    }

    @Test("Match Case off compares a number column as a number and still folds a pattern on it")
    func numberColumnIsNotFolded() {
        let decimal = Self.castingCondition(
            column: "price", type: .decimal(rawType: "numeric"), op: .equal, value: "5.5", isCaseSensitive: false
        )
        let pattern = Self.castingCondition(
            column: "price", type: .decimal(rawType: "numeric"), op: .contains, value: "5", isCaseSensitive: false
        )
        #expect(decimal == "\"price\" = 5.5")
        #expect(pattern == "CAST(\"price\" AS TEXT) ILIKE '%5%' ESCAPE '!'")
    }

    // MARK: - FLOAT on MySQL

    private static func floatCondition(
        _ op: FilterOperator,
        _ value: String,
        rawType: String = "FLOAT",
        databaseType: DatabaseType = .mysql
    ) -> String? {
        FilterSQLGenerator(
            dialect: mysqlDialect, columns: ["f"], columnTypes: [.decimal(rawType: rawType)], databaseType: databaseType
        ).generateCondition(from: TestFixtures.makeTableFilter(column: "f", op: op, value: value))
    }

    @Test("A FLOAT is filtered by the double the server compares, so the value on screen finds its row")
    func floatFilterFindsTheShownValue() {
        #expect(Self.floatCondition(.equal, "3.1415927") == "`f` = '3.1415927410125732'")
        #expect(Self.floatCondition(.inList, "0.3, 5") == "`f` IN ('0.30000001192092896', '5.0')")
        #expect(Self.floatCondition(.equal, "-3.4028234e38") == "`f` = '-3.4028234663852886e+38'")
        #expect(Self.floatCondition(.greaterThan, "16777217") == "`f` > 16777217")
        #expect(Self.floatCondition(.equal, "0.30000001192092896") == "`f` = 0.30000001192092896")
        #expect(Self.floatCondition(.equal, "0.3", rawType: "DOUBLE") == "`f` = 0.3")
        #expect(Self.floatCondition(.equal, "0.3", rawType: "float(7,2)") == "`f` = 0.3")
        #expect(Self.floatCondition(.equal, "0.3", databaseType: .starrocks) == "`f` = 0.3")
    }

    // MARK: - JSON on MySQL

    private static func jsonCondition(
        _ op: FilterOperator,
        _ value: String,
        secondValue: String? = nil,
        databaseType: DatabaseType = .mysql,
        product: String? = nil
    ) -> String? {
        FilterSQLGenerator(
            dialect: mysqlDialect,
            columns: ["doc"],
            columnTypes: [.json(rawType: "JSON")],
            databaseType: databaseType,
            server: product.map { PluginServerIdentity(product: $0, version: nil, report: nil) }
        ).generateCondition(from: TestFixtures.makeTableFilter(column: "doc", op: op, value: value, secondValue: secondValue))
    }

    @Test("MySQL compares a JSON column with a JSON value, not with a string", arguments: [
        (.equal, "`doc` = CAST('5' AS JSON)"),
        (.notEqual, "`doc` != CAST('5' AS JSON)"),
        (.greaterThan, "`doc` > CAST('5' AS JSON)"),
        (.lessOrEqual, "`doc` <= CAST('5' AS JSON)"),
        (.inList, "`doc` IN (CAST('5' AS JSON))"),
        (.notInList, "`doc` NOT IN (CAST('5' AS JSON))"),
        (.contains, "`doc` LIKE '%5%'")
    ] as [(FilterOperator, String)])
    func mysqlCastsJSON(op: FilterOperator, expected: String) {
        #expect(Self.jsonCondition(op, "5") == expected)
    }

    @Test("Text that is not JSON stays a string literal, which finds a JSON string")
    func plainTextIsNotCast() {
        #expect(Self.jsonCondition(.equal, "abc") == "`doc` = 'abc'")
        #expect(Self.jsonCondition(.equal, "{\"a\": 'x'}") == "`doc` = '{\"a\": ''x''}'")
    }

    @Test("A JSON null is a value, and NULL is not")
    func jsonNull() {
        #expect(Self.jsonCondition(.equal, "null") == "`doc` = CAST('null' AS JSON)")
        #expect(Self.jsonCondition(.equal, "NULL") == "`doc` IS NULL")
        #expect(Self.jsonCondition(.inList, "null, NULL") == "(`doc` IN (CAST('null' AS JSON)) OR `doc` IS NULL)")
    }

    @Test("A JSON list keeps the commas inside its values")
    func jsonListKeepsObjectsWhole() {
        #expect(
            Self.jsonCondition(.inList, "{\"a\": 1, \"b\": 2}, abc, 5")
                == "`doc` IN (CAST('{\"a\": 1, \"b\": 2}' AS JSON), 'abc', CAST('5' AS JSON))"
        )
    }

    @Test("A JSON range is two comparisons, since BETWEEN reads its ends as strings")
    func jsonBetween() {
        #expect(
            Self.jsonCondition(.between, "5", secondValue: "8")
                == "(`doc` >= CAST('5' AS JSON) AND `doc` <= CAST('8' AS JSON))"
        )
    }

    @Test("The server decides, not the connection's type: MariaDB has no JSON cast")
    func theServerDecides() {
        #expect(Self.jsonCondition(.equal, "5", product: "MariaDB") == "`doc` = '5'")
        #expect(Self.jsonCondition(.equal, "5", databaseType: .mariadb) == "`doc` = '5'")
        #expect(Self.jsonCondition(.equal, "5", databaseType: .mariadb, product: "MySQL") == "`doc` = CAST('5' AS JSON)")
        #expect(Self.jsonCondition(.equal, "5", databaseType: .postgresql) == "`doc` = '5'")
    }
}
