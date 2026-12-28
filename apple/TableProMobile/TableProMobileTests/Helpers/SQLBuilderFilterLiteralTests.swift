import Foundation
import TableProModels
import TableProQuery
import TableProSQLGrammar
import Testing
@testable import TableProMobile

struct SQLBuilderFilterLiteralTests {
    private let idFilter = [TableFilter(columnName: "id", filterOperator: .equal, value: "5")]
    private let codeFilter = [TableFilter(columnName: "code", filterOperator: .equal, value: "02134")]
    private let codeColumns = [ColumnInfo(name: "code", typeName: "TEXT")]
    private let sorted = SortState(columns: [SortColumn(name: "id", ascending: true)])

    @Test("A SQL Server filtered select and count close the bracket around the column")
    func mssqlFilteredSelectAndCount() {
        #expect(SQLBuilder.buildFilteredSelect(
            table: "orders", schema: nil, type: .mssql,
            filters: idFilter, logicMode: .and, limit: 10, offset: 0
        ).hasPrefix("SELECT * FROM [orders] WHERE [id] = 5 "))
        #expect(SQLBuilder.buildFilteredSelect(
            table: "orders", schema: nil, type: .mssql,
            filters: idFilter, logicMode: .and, sortState: sorted, limit: 10, offset: 0
        ).hasPrefix("SELECT * FROM [orders] WHERE [id] = 5 ORDER BY [id] ASC"))
        #expect(SQLBuilder.buildFilteredCount(
            table: "orders", schema: nil, type: .mssql, filters: idFilter, logicMode: .and
        ) == "SELECT COUNT(*) FROM [orders] WHERE [id] = 5")
    }

    @Test("A SQL Server search with a filter closes the bracket around the column")
    func mssqlSearchSelectAndCount() {
        #expect(SQLBuilder.buildSearchSelect(
            table: "orders", schema: nil, type: .mssql,
            searchText: "", searchColumns: [], filters: idFilter, limit: 10, offset: 0
        ).hasPrefix("SELECT * FROM [orders] WHERE ([id] = 5) "))
        #expect(SQLBuilder.buildSearchCount(
            table: "orders", schema: nil, type: .mssql,
            searchText: "", searchColumns: [], filters: idFilter
        ) == "SELECT COUNT(*) FROM [orders] WHERE ([id] = 5)")
    }

    @Test("Every filtered and search builder hands the column types to the filter")
    func columnsReachTheFilter() {
        let quoted = "\"code\" = '02134'"
        #expect(SQLBuilder.buildFilteredSelect(
            table: "zips", schema: nil, type: .sqlite,
            filters: codeFilter, logicMode: .and, columns: codeColumns, limit: 10, offset: 0
        ).contains(quoted))
        #expect(SQLBuilder.buildFilteredSelect(
            table: "zips", schema: nil, type: .sqlite,
            filters: codeFilter, logicMode: .and, columns: codeColumns, sortState: sorted, limit: 10, offset: 0
        ).contains(quoted))
        #expect(SQLBuilder.buildFilteredCount(
            table: "zips", schema: nil, type: .sqlite,
            filters: codeFilter, logicMode: .and, columns: codeColumns
        ).contains(quoted))
        #expect(SQLBuilder.buildSearchSelect(
            table: "zips", schema: nil, type: .sqlite,
            searchText: "", searchColumns: [], filters: codeFilter, columns: codeColumns, limit: 10, offset: 0
        ).contains(quoted))
        #expect(SQLBuilder.buildSearchCount(
            table: "zips", schema: nil, type: .sqlite,
            searchText: "", searchColumns: [], filters: codeFilter, columns: codeColumns
        ).contains(quoted))
    }

    @Test("A MySQL filter value ending in a backslash leaves the literal closed")
    func mysqlTrailingBackslash() {
        let filters = [TableFilter(columnName: "path", filterOperator: .equal, value: "C:\\temp\\")]
        #expect(SQLBuilder.buildFilteredCount(
            table: "files", schema: nil, type: .mysql, filters: filters, logicMode: .and
        ) == "SELECT COUNT(*) FROM `files` WHERE `path` = 'C:\\\\temp\\\\'")
    }

    @Test("A filter follows the backslash rule the session reported")
    func filterFollowsTheSession() {
        let filters = [TableFilter(columnName: "path", filterOperator: .equal, value: #"C:\temp\"#)]
        let literal = SQLSessionLexicalFacts(determined: .backslashEscapesInSingleQuotes, enabled: [])
        let escaping = SQLSessionLexicalFacts(
            determined: .backslashEscapesInSingleQuotes, enabled: .backslashEscapesInSingleQuotes
        )
        let count = { (type: DatabaseType, session: SQLSessionLexicalFacts) -> String in
            let driver = MockDatabaseDriver()
            driver.settledLexicalFacts = session
            return SQLBuilder.buildFilteredCount(
                table: "files", schema: nil, type: type, filters: filters, logicMode: .and, driver: driver
            )
        }

        #expect(count(.mysql, literal) == #"SELECT COUNT(*) FROM `files` WHERE `path` = 'C:\temp\'"#)
        #expect(count(.postgresql, escaping).contains(#"'C:\\temp\\'"#))
        #expect(count(.postgresql, literal).contains(#"'C:\temp\'"#))
    }

    private func search(_ type: DatabaseType, _ text: String) -> String {
        SQLBuilder.buildSearchCount(
            table: "t", schema: nil, type: type, searchText: text, searchColumns: [ColumnInfo(name: "name", typeName: "TEXT")]
        )
    }

    @Test("A search for a whole FLOAT compares the stored value beside the server's six digits")
    func mysqlSearchFindsAWholeFloat() {
        let float = [ColumnInfo(name: "f", typeName: "FLOAT")]
        let count = { (text: String, type: DatabaseType) in
            SQLBuilder.buildSearchCount(table: "t", schema: nil, type: type, searchText: text, searchColumns: float)
        }
        #expect(count("3.1415927", .mysql)
            == "SELECT COUNT(*) FROM `t` WHERE (CAST(`f` AS CHAR) LIKE '%3.1415927%' OR `f` = 3.1415927410125732)")
        #expect(count("pi", .mysql) == "SELECT COUNT(*) FROM `t` WHERE (CAST(`f` AS CHAR) LIKE '%pi%')")
        #expect(count("0.1", .duckdb).contains("0.10000000149011612") == false)
    }

    @Test("A search with no column to look in finds nothing")
    func searchWithoutColumnsFindsNothing() {
        #expect(SQLBuilder.buildSearchCount(table: "t", schema: nil, type: .mysql, searchText: "a", searchColumns: [])
            == "SELECT COUNT(*) FROM `t` WHERE (1 = 0)")
    }

    @Test("A MySQL search keeps a backslash literal through the string and the pattern")
    func mysqlSearchBackslashIsLiteral() {
        #expect(search(.mysql, #"a\b"#) == #"SELECT COUNT(*) FROM `t` WHERE (CAST(`name` AS CHAR) LIKE '%a\\\\b%')"#)
    }

    @Test("A SQL Server search escapes an opening bracket")
    func mssqlSearchEscapesBracket() {
        #expect(search(.mssql, "[a]") == "SELECT COUNT(*) FROM [t] WHERE (CAST([name] AS NVARCHAR(MAX)) LIKE N'%![a]%' ESCAPE '!')")
    }

    // CAST reads a DATE by the session's NLS settings, so a search for 2024-01 found no row.
    @Test("An Oracle search matches a date's text as the grid shows it, and casts any other column")
    func oracleSearchMatchesTheShownDate() {
        let sql = SQLBuilder.buildSearchCount(
            table: "T", schema: nil, type: .oracle, searchText: "2024-01",
            searchColumns: [ColumnInfo(name: "D", typeName: "DATE"), ColumnInfo(name: "N", typeName: "NUMBER(9)")]
        )
        #expect(sql.contains("TO_CHAR(\"D\", 'YYYY-MM-DD HH24:MI:SS') LIKE '%2024-01%'"))
        #expect(sql.contains("CAST(\"N\" AS VARCHAR2(4000)) LIKE "))
    }

    // TO_CHAR writes EUROPE/PARIS where the grid shows Europe/Paris.
    @Test("An Oracle search for a region ignores case")
    func oracleSearchForARegionIgnoresCase() {
        let sql = SQLBuilder.buildSearchCount(
            table: "T", schema: nil, type: .oracle, searchText: "Paris",
            searchColumns: [ColumnInfo(name: "Z", typeName: "TIMESTAMP(6) WITH TIME ZONE")]
        )
        #expect(sql.contains("(LOWER(CASE WHEN TO_CHAR(\"Z\", 'TZR')"))
        #expect(sql.contains(" LIKE LOWER('%Paris%')"))
    }

    // A combining mark joins the quote into one grapheme cluster.
    @Test("A search quote fused with a combining mark is still escaped")
    func searchFusedQuoteIsEscaped() {
        #expect(
            search(.postgresql, "x'\u{0301})")
                == "SELECT COUNT(*) FROM \"t\" WHERE (CAST(\"name\" AS TEXT) ILIKE '%x''\u{0301})%' ESCAPE '!')"
        )
    }

    // ClickHouse reads backslash escapes inside backticks, so a name ending in a backslash would leave the quote open.
    @Test("A ClickHouse filter quotes its column the way the table and the writes do")
    func clickHouseColumnEndingInABackslash() {
        let filters = [TableFilter(columnName: "a\\", filterOperator: .equal, value: "x")]
        let sql = SQLBuilder.buildFilteredCount(table: "t", schema: nil, type: .clickhouse, filters: filters, logicMode: .and)
        #expect(sql.contains("WHERE `a\\\\` = 'x'"))
    }

    // ClickHouse has no lowerUTF8 or LIKE for numbers, and CAST to a plain String fails on a NULL.
    @Test("Contains on a ClickHouse number column reads it as nullable text")
    func clickHousePatternOnANumberIsCast() {
        let contains = TableFilter(columnName: "id", filterOperator: .contains, value: "1")
        #expect(count(.clickhouse, contains, ColumnInfo(name: "id", typeName: "Int32")).contains("CAST(`id` AS Nullable(String))"))
        #expect(!count(.clickhouse, contains, ColumnInfo(name: "id", typeName: "String")).contains("CAST("))
    }

    private func count(_ type: DatabaseType, _ filter: TableFilter, _ column: ColumnInfo) -> String {
        SQLBuilder.buildFilteredCount(table: "t", schema: nil, type: type, filters: [filter], logicMode: .and, columns: [column])
    }

    // Open Table on a PostgreSQL bit(3) key ran `"b" = 101`, which has no operator, and the browser showed the error.
    @Test("A PostgreSQL bit or boolean filter compares a quoted value")
    func postgresBitAndBooleanAreQuoted() {
        let bit = ColumnInfo(name: "b", typeName: "bit")
        #expect(count(.postgresql, TableFilter(columnName: "b", value: "101"), bit) == "SELECT COUNT(*) FROM \"t\" WHERE \"b\" = '101'")
        let flag = ColumnInfo(name: "f", typeName: "boolean")
        #expect(count(.postgresql, TableFilter(columnName: "f", value: "1"), flag) == "SELECT COUNT(*) FROM \"t\" WHERE \"f\" = '1'")
    }

    @Test("Contains on a non-character column reads it as the engine's text type")
    func patternOnNonCharacterColumnIsCast() {
        let id = ColumnInfo(name: "id", typeName: "integer")
        let contains = TableFilter(columnName: "id", filterOperator: .contains, value: "5")
        #expect(count(.postgresql, contains, id).hasSuffix("WHERE CAST(\"id\" AS TEXT) ILIKE '%5%' ESCAPE '!'"))
        #expect(count(.duckdb, contains, ColumnInfo(name: "id", typeName: "INTEGER"))
            .hasSuffix("WHERE CAST(\"id\" AS VARCHAR) ILIKE '%5%' ESCAPE '!'"))
        #expect(count(.mysql, contains, id).hasSuffix("WHERE `id` LIKE '%5%'"))
        let uuid = TableFilter(columnName: "u", filterOperator: .contains, value: "a0")
        #expect(count(.postgresql, uuid, ColumnInfo(name: "u", typeName: "uuid"))
            .hasSuffix("WHERE CAST(\"u\" AS TEXT) ILIKE '%a0%' ESCAPE '!'"))
        let day = TableFilter(columnName: "d", filterOperator: .contains, value: "2026")
        #expect(count(.redshift, day, ColumnInfo(name: "d", typeName: "date"))
            .hasSuffix("WHERE LOWER(CAST(\"d\" AS TEXT)) LIKE LOWER('%2026%') ESCAPE '!'"))
        let name = ColumnInfo(name: "name", typeName: "character varying")
        #expect(count(.postgresql, TableFilter(columnName: "name", filterOperator: .contains, value: "a"), name)
            .hasSuffix("WHERE \"name\" ILIKE '%a%' ESCAPE '!'"))
    }

    // Oracle refuses a plain '2020-01-31' for a DATE with ORA-01861.
    @Test("Every filtered, search and export query writes a value the way the driver spells its column's type")
    func typedValuesReachEveryQuery() {
        let driver = MockDatabaseDriver()
        driver.typedLiteral = { value, type in type == "DATE" ? "DATE<\(value)>" : nil }
        let columns = [ColumnInfo(name: "D", typeName: "DATE"), ColumnInfo(name: "NAME", typeName: "VARCHAR2")]
        let filters = [
            TableFilter(columnName: "D", filterOperator: .between, value: "2020", secondValue: "2021"),
            TableFilter(columnName: "NAME", value: "a")
        ]
        let condition = #""D" BETWEEN DATE<2020> AND DATE<2021> AND "NAME" = 'a'"#
        #expect(SQLBuilder.buildFilteredSelect(
            table: "T", schema: nil, type: .oracle, filters: filters, logicMode: .and, columns: columns, driver: driver,
            limit: 10, offset: 0
        ) == "SELECT * FROM (SELECT * FROM \"T\" WHERE \(condition)) WHERE ROWNUM <= 10")
        #expect(SQLBuilder.buildFilteredCount(
            table: "T", schema: nil, type: .oracle, filters: filters, logicMode: .and, columns: columns, driver: driver
        ) == "SELECT COUNT(*) FROM \"T\" WHERE \(condition)")
        #expect(SQLBuilder.buildSearchSelect(
            table: "T", schema: nil, type: .oracle, searchText: "b", searchColumns: [columns[1]],
            filters: filters, columns: columns, driver: driver, limit: 10, offset: 0
        ).contains("AND (\(condition))"))
        #expect(SQLBuilder.buildSearchCount(
            table: "T", schema: nil, type: .oracle, searchText: "b", searchColumns: [columns[1]],
            filters: filters, columns: columns, driver: driver
        ).hasSuffix("AND (\(condition))"))
        #expect(SQLBuilder.buildExportSelect(
            table: "T", schema: nil, type: .oracle, filters: filters, columns: columns, driver: driver
        ) == "SELECT * FROM \"T\" WHERE (\(condition))")
    }

    @Test("A driver with no spelling of its own leaves every engine's filter as it was", arguments: [
        DatabaseType.postgresql, .mysql, .mssql, .sqlite, .oracle, .clickhouse
    ])
    func untypedDriverChangesNothing(type: DatabaseType) {
        let columns = [ColumnInfo(name: "d", typeName: "DATE"), ColumnInfo(name: "n", typeName: "INTEGER")]
        let filters = [
            TableFilter(columnName: "d", value: "2020-01-31"),
            TableFilter(columnName: "n", filterOperator: .in, value: "1, 2"),
            TableFilter(columnName: "n", filterOperator: .like, value: "5")
        ]
        #expect(SQLBuilder.buildFilteredCount(
            table: "t", schema: nil, type: type, filters: filters, logicMode: .and, columns: columns, driver: MockDatabaseDriver()
        ) == SQLBuilder.buildFilteredCount(
            table: "t", schema: nil, type: type, filters: filters, logicMode: .and, columns: columns
        ))
    }
}
