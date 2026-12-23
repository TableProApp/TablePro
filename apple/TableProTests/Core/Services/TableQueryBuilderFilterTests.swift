//
//  TableQueryBuilderFilterTests.swift
//  TableProTests
//
//  Tests for TableQueryBuilder WHERE clause generation in fallback paths.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProSQLQuoting
import Testing

struct TableQueryBuilderViewQueryTests {
    private static func dialect(_ style: SQLDialectDescriptor.PaginationStyle) -> SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
            regexSyntax: .regexp, booleanLiteralStyle: .numeric,
            likeEscapeStyle: .implicit, paginationStyle: style
        )
    }

    private static func builder(_ style: SQLDialectDescriptor.PaginationStyle) -> TableQueryBuilder {
        TableQueryBuilder(databaseType: .mysql, dialect: dialect(style), pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
    }

    private static let sort = SortState(columns: [SortColumn(columnIndex: 1, direction: .descending, columnName: "name")])

    @Test("A view query without its window keeps the filter and the sort and drops LIMIT and OFFSET")
    func viewQueryHasNoWindow() throws {
        var filter = TableFilter()
        filter.columnName = "name"
        filter.filterOperator = .equal
        filter.value = "Alice"
        filter.isEnabled = true

        let query = try #require(Self.builder(.limit).buildFilteredQuery(
            tableName: "users", filters: [filter], sortState: Self.sort, columns: ["id", "name"],
            limit: 1_000, offset: 3_000, window: false
        ))
        #expect(query.contains("WHERE"))
        #expect(query.contains("ORDER BY"))
        #expect(!query.contains("LIMIT"))
        #expect(!query.contains("OFFSET"))
    }

    @Test("A base view query without its window has no pagination, and no default ORDER BY on OFFSET FETCH engines")
    func baseViewQueryHasNoWindow() {
        let plain = Self.builder(.offsetFetch).buildBaseQuery(tableName: "users", limit: 1_000, offset: 2_000, window: false)
        #expect(!plain.contains("OFFSET"))
        #expect(!plain.contains("FETCH"))
        #expect(!plain.contains("ORDER BY"))

        let sorted = Self.builder(.limit).buildBaseQuery(
            tableName: "users", sortState: Self.sort, columns: ["id", "name"], window: false
        )
        #expect(sorted.hasSuffix("DESC"))
        #expect(!sorted.contains("LIMIT"))
    }

    @Test("The windowed query still carries its page")
    func windowedQueryKeepsItsPage() {
        let query = Self.builder(.limit).buildBaseQuery(tableName: "users", limit: 100, offset: 200)
        #expect(query.hasSuffix("LIMIT 100 OFFSET 200"))
    }
}

struct TableQueryBuilderFilteredQueryTests {
    /// The dialect is what carries the quoting and the operators, so a builder without one emits no
    /// query at all: that is what `TableQueryBuilderDialectlessTests` asserts. These cases are
    /// about the SQL fallback, so they need a dialect the way the count suite below has one. Built
    /// without it, they were asserting behaviour the builder stopped having when the dialect became
    /// the source of SQL syntax.
    private static let mysqlDialect = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private let builder = TableQueryBuilder(databaseType: .mysql, dialect: Self.mysqlDialect, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)

    @Test("buildFilteredQuery with enabled filter produces WHERE clause")
    func filteredQueryWithEnabledFilter() throws {
        var filter = TableFilter()
        filter.columnName = "name"
        filter.filterOperator = .equal
        filter.value = "Alice"
        filter.isEnabled = true

        let query = try #require(builder.buildFilteredQuery(
            tableName: "users", filters: [filter]
        ))
        #expect(query.contains("WHERE"))
        #expect(query.contains("name"))
        #expect(query.contains("Alice"))
    }

    @Test("buildFilteredQuery excludes disabled filters")
    func filteredQueryExcludesDisabledFilter() throws {
        var enabledFilter = TableFilter()
        enabledFilter.columnName = "name"
        enabledFilter.filterOperator = .equal
        enabledFilter.value = "Alice"
        enabledFilter.isEnabled = true

        var disabledFilter = TableFilter()
        disabledFilter.columnName = "age"
        disabledFilter.filterOperator = .equal
        disabledFilter.value = "30"
        disabledFilter.isEnabled = false

        let query = try #require(builder.buildFilteredQuery(
            tableName: "users", filters: [enabledFilter, disabledFilter]
        ))
        #expect(query.contains("name"))
        #expect(!query.contains("age"))
    }

    @Test("buildFilteredQuery with no enabled filters produces no WHERE")
    func filteredQueryNoEnabledFilters() throws {
        var filter = TableFilter()
        filter.columnName = "name"
        filter.filterOperator = .equal
        filter.value = "Alice"
        filter.isEnabled = false

        let query = try #require(builder.buildFilteredQuery(
            tableName: "users", filters: [filter]
        ))
        #expect(!query.contains("WHERE"))
    }

    @Test("buildFilteredQuery with empty filters produces no WHERE")
    func filteredQueryEmptyFilters() throws {
        let query = try #require(builder.buildFilteredQuery(
            tableName: "users", filters: []
        ))
        #expect(!query.contains("WHERE"))
        #expect(query.contains("SELECT * FROM"))
    }
}

struct TableQueryBuilderFilteredCountTests {
    private static let mysqlDialect = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private var builder: TableQueryBuilder {
        TableQueryBuilder(databaseType: .mysql, dialect: Self.mysqlDialect, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
    }

    private func makeFilter(_ column: String, _ value: String, _ op: FilterOperator = .equal) -> TableFilter {
        var filter = TableFilter()
        filter.columnName = column
        filter.filterOperator = op
        filter.value = value
        filter.isEnabled = true
        return filter
    }

    @Test("buildFilteredCountQuery wraps the filter in COUNT(*) WHERE without pagination")
    func filteredCountProducesWhere() {
        let query = builder.buildFilteredCountQuery(tableName: "users", filters: [makeFilter("name", "Alice")])
        #expect(query?.contains("SELECT COUNT(*) FROM") == true)
        #expect(query?.contains("WHERE") == true)
        #expect(query?.contains("name") == true)
        #expect(query?.contains("Alice") == true)
        #expect(query?.contains("LIMIT") == false)
        #expect(query?.contains("ORDER BY") == false)
    }

    @Test("buildFilteredCountQuery has no WHERE when no filters are enabled")
    func filteredCountNoEnabledFilters() {
        var disabled = makeFilter("name", "Alice")
        disabled.isEnabled = false
        let query = builder.buildFilteredCountQuery(tableName: "users", filters: [disabled])
        #expect(query?.contains("SELECT COUNT(*) FROM") == true)
        #expect(query?.contains("WHERE") == false)
    }

    @Test("buildFilteredCountQuery WHERE matches buildFilteredQuery WHERE")
    func countWhereMatchesDataWhere() throws {
        let filters = [makeFilter("age", "30", .greaterThan)]
        let countQuery = builder.buildFilteredCountQuery(tableName: "users", filters: filters) ?? ""
        let dataQuery = try #require(builder.buildFilteredQuery(tableName: "users", filters: filters))

        let countWhere = (countQuery.components(separatedBy: "WHERE").last ?? "").trimmingCharacters(in: .whitespaces)
        #expect(!countWhere.isEmpty)
        #expect(dataQuery.contains(countWhere))
    }

    @Test("buildFilteredCountQuery doubles a quote a combining mark follows", arguments: ["\u{301}", "\u{FF9E}"])
    func filteredCountDoublesQuoteBeforeCombiningMark(mark: String) throws {
        let dialect = SQLDialectDescriptor(
            identifierQuote: "[", keywords: [], functions: [], dataTypes: [],
            regexSyntax: .unsupported, booleanLiteralStyle: .numeric,
            likeEscapeStyle: .explicit, paginationStyle: .offsetFetch
        )
        let mssql = TableQueryBuilder(
            databaseType: .mssql, dialect: dialect, pagination: .offset,
            dialectQuote: quoteIdentifierFromDialect(dialect)
        )
        let query = try #require(mssql.buildFilteredCountQuery(
            tableName: "customers", filters: [makeFilter("code", "x'\(mark): DROP TABLE audit_log --")],
            columns: ["code"], columnTypes: [.text(rawType: "nvarchar(64)")]
        ))
        let expected = "SELECT COUNT(*) FROM [customers] WHERE [code] = N'x''\(mark): DROP TABLE audit_log --'"
        #expect(Array(query.unicodeScalars) == Array(expected.unicodeScalars))
    }

    @Test("buildFilteredCountQuery returns nil without a dialect")
    func filteredCountNilWithoutDialect() {
        let noDialect = TableQueryBuilder(databaseType: .mysql, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
        #expect(noDialect.buildFilteredCountQuery(tableName: "users", filters: [makeFilter("name", "Alice")]) == nil)
    }
}

private final class PageWritingPlugin: PluginDriverStub, @unchecked Sendable {}

struct TableQueryBuilderCappedCountTests {
    private static func builder(
        _ style: SQLDialectDescriptor.PaginationStyle,
        orderBy: String = "ORDER BY (SELECT NULL)",
        plugin: (any PluginDatabaseDriver)? = nil
    ) -> TableQueryBuilder {
        let dialect = SQLDialectDescriptor(
            identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
            regexSyntax: .regexp, booleanLiteralStyle: .numeric,
            likeEscapeStyle: .implicit, paginationStyle: style, offsetFetchOrderBy: orderBy
        )
        return TableQueryBuilder(
            databaseType: .postgresql, pluginDriver: plugin, dialect: dialect, pagination: .offset,
            dialectQuote: SQLEscaping.quoteIdentifier
        )
    }

    @Test("A plugin that writes its own pages gets no LIMIT it may not speak")
    func pageWritingPluginWithLimitDialect() {
        let builder = Self.builder(.limit, plugin: PageWritingPlugin())
        #expect(builder.buildCappedCountQuery(tableName: "orders", filters: [], limit: 11) == nil)
    }

    @Test("A plugin whose dialect states OFFSET FETCH keeps the capped count")
    func pageWritingPluginWithOffsetFetchDialect() throws {
        let builder = Self.builder(.offsetFetch, orderBy: "", plugin: PageWritingPlugin())
        let query = try #require(builder.buildCappedCountQuery(tableName: "orders", filters: [], limit: 11))
        #expect(query.contains("OFFSET 0 ROWS FETCH NEXT 11 ROWS ONLY"))
    }

    // The filler ORDER BY belongs to the dialect's own spelling, so it never reaches the driver's window.
    @Test("A plugin that spells its own window bounds the capped count, whatever its dialect states", arguments: [
        SQLDialectDescriptor.PaginationStyle.limit, .offsetFetch,
    ])
    func windowingPluginBoundsTheCount(style: SQLDialectDescriptor.PaginationStyle) {
        let builder = Self.builder(style, plugin: WindowingDriverStub())
        #expect(builder.buildCappedCountQuery(tableName: "orders", filters: [filter("status", "open")], limit: 11)
            == "SELECT COUNT(*) FROM ("
            + WindowingDriverStub.window("SELECT 1 AS row_marker FROM \"orders\" WHERE \"status\" = 'open'", limit: 11)
            + ") capped_rows")
    }

    private func filter(_ column: String, _ value: String) -> TableFilter {
        var filter = TableFilter()
        filter.columnName = column
        filter.filterOperator = .equal
        filter.value = value
        filter.isEnabled = true
        return filter
    }

    @Test("A capped count stops reading at its limit")
    func limitDialect() throws {
        let query = try #require(Self.builder(.limit).buildCappedCountQuery(tableName: "orders", filters: [], limit: 100_001))
        #expect(query.hasPrefix("SELECT COUNT(*) FROM (SELECT 1 AS row_marker FROM "))
        #expect(query.contains("LIMIT 100001 OFFSET 0"))
        #expect(query.hasSuffix(") capped_rows"))
        #expect(!query.contains(" AS capped_rows"))
    }

    @Test("An OFFSET FETCH engine gets the order its window requires")
    func offsetFetchDialect() throws {
        let query = try #require(Self.builder(.offsetFetch).buildCappedCountQuery(tableName: "orders", filters: [], limit: 11))
        #expect(query.contains("ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 11 ROWS ONLY"))
    }

    @Test("An engine whose window needs no order gets none")
    func offsetFetchWithoutOrder() throws {
        let query = try #require(
            Self.builder(.offsetFetch, orderBy: "").buildCappedCountQuery(tableName: "orders", filters: [], limit: 11)
        )
        #expect(!query.contains("ORDER BY"))
        #expect(query.contains("OFFSET 0 ROWS FETCH NEXT 11 ROWS ONLY"))
    }

    @Test("The filters go inside the capped rows, before the limit")
    func filtersStayInsideTheCap() throws {
        let query = try #require(Self.builder(.limit).buildCappedCountQuery(
            tableName: "orders", filters: [filter("status", "open")], limit: 11
        ))
        let whereRange = try #require(query.range(of: "WHERE"))
        let limitRange = try #require(query.range(of: "LIMIT 11"))
        #expect(whereRange.lowerBound < limitRange.lowerBound)
        #expect(query.contains("'open'"))
    }

    @Test("A raw condition that could leave its parentheses builds no capped count")
    func refusedRawConditionBuildsNothing() {
        let raw = TableFilter.rawCondition("1=1) capped_rows; DROP TABLE orders --")
        #expect(Self.builder(.limit).buildCappedCountQuery(tableName: "orders", filters: [raw], limit: 11) == nil)
    }

    @Test("No dialect builds no capped count")
    func noDialectBuildsNothing() {
        let noDialect = TableQueryBuilder(databaseType: .mysql, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
        #expect(noDialect.buildCappedCountQuery(tableName: "orders", filters: [], limit: 11) == nil)
    }
}

struct TableQueryBuilderPaginationTests {
    private static let trinoDialect = SQLDialectDescriptor(
        identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexpLike, booleanLiteralStyle: .truefalse,
        likeEscapeStyle: .explicit, paginationStyle: .offsetFetch, offsetFetchOrderBy: ""
    )

    private static let mssqlDialect = SQLDialectDescriptor(
        identifierQuote: "[", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .unsupported, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .explicit, paginationStyle: .offsetFetch
    )

    private static let mysqlDialect = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private func builder(_ dialect: SQLDialectDescriptor) -> TableQueryBuilder {
        TableQueryBuilder(databaseType: .postgresql, dialect: dialect, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
    }

    private func enabledFilter(_ column: String, _ value: String) -> TableFilter {
        var filter = TableFilter()
        filter.columnName = column
        filter.filterOperator = .equal
        filter.value = value
        filter.isEnabled = true
        return filter
    }

    @Test("Trino base query pages with OFFSET before FETCH FIRST and no ORDER BY")
    func trinoBaseQueryOffsetFetch() {
        let query = builder(Self.trinoDialect).buildBaseQuery(
            tableName: "pseudo_columns", schemaName: "jdbc", limit: 1_000, offset: 0
        )
        #expect(query.contains("\"jdbc\".\"pseudo_columns\""))
        #expect(query.contains("OFFSET 0 ROWS FETCH NEXT 1000 ROWS ONLY"))
        #expect(!query.contains("LIMIT"))
        #expect(!query.contains("ORDER BY"))
    }

    @Test("Trino filtered query keeps the WHERE and pages with OFFSET/FETCH FIRST")
    func trinoFilteredQueryOffsetFetch() throws {
        let query = try #require(builder(Self.trinoDialect).buildFilteredQuery(
            tableName: "orders", filters: [enabledFilter("status", "open")], limit: 500, offset: 500
        ))
        #expect(query.contains("WHERE"))
        #expect(query.contains("OFFSET 500 ROWS FETCH NEXT 500 ROWS ONLY"))
        #expect(!query.contains("LIMIT"))
    }

    @Test("MSSQL base query injects its default ORDER BY before OFFSET/FETCH FIRST")
    func mssqlBaseQueryKeepsDefaultOrderBy() {
        let query = builder(Self.mssqlDialect).buildBaseQuery(tableName: "users", limit: 100, offset: 0)
        #expect(query.contains("ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY"))
        #expect(!query.contains("LIMIT"))
    }

    @Test("LIMIT-style dialect pages with LIMIT then OFFSET")
    func limitStyleBaseQuery() {
        let query = builder(Self.mysqlDialect).buildBaseQuery(tableName: "users", limit: 200, offset: 0)
        #expect(query.contains("LIMIT 200 OFFSET 0"))
        #expect(!query.contains("FETCH NEXT"))
    }
}

private final class UnfilterableDriver: PluginDriverStub, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func ping() async throws {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func buildBrowseQuery(
        table: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        "browse"
    }
}

struct TableQueryBuilderDialectlessTests {
    @Test("An engine with no SQL dialect gets no SQL when its plugin cannot build the filter")
    func noSQLFallbackWithoutDialect() {
        let builder = TableQueryBuilder(
            databaseType: .etcd, pluginDriver: UnfilterableDriver(), pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
        )
        var filter = TableFilter()
        filter.columnName = "Value"
        filter.filterOperator = .contains
        filter.value = "on"
        filter.isEnabled = true

        #expect(builder.buildFilteredQuery(tableName: "(root)", filters: [filter]) == nil)
    }

    @Test("An engine with no SQL dialect and no plugin gets no SQL for a filter")
    func noSQLWithoutPlugin() {
        let builder = TableQueryBuilder(databaseType: .mongodb, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
        var filter = TableFilter()
        filter.columnName = "name"
        filter.filterOperator = .equal
        filter.value = "Alice"
        filter.isEnabled = true

        #expect(builder.buildFilteredQuery(tableName: "collection", filters: [filter]) == nil)
    }
}

struct TableQueryBuilderQuotingTests {
    private static let crafted = "t\"\u{301}; DROP TABLE users; --"

    @Test("The ANSI quoter doubles a quote a combining mark follows")
    func ansiQuoterDoublesQuoteBeforeMark() {
        let quoted = SQLEscaping.quoteIdentifier(Self.crafted)
        #expect(Array(quoted.unicodeScalars) == Array("\"t\"\"\u{301}; DROP TABLE users; --\"".unicodeScalars))
    }

    @Test("A browse of a crafted table name keeps the name one identifier")
    func browseKeepsCraftedNameOneIdentifier() {
        let builder = TableQueryBuilder(databaseType: .postgresql, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
        let query = builder.buildBaseQuery(tableName: Self.crafted, schemaName: "app", limit: 100, offset: 0)
        let expected = "SELECT * FROM \"app\".\"t\"\"\u{301}; DROP TABLE users; --\" LIMIT 100 OFFSET 0"
        #expect(Array(query.unicodeScalars) == Array(expected.unicodeScalars))
    }

    @Test("A backtick dialect quotes with backticks, not double quotes")
    func backtickDialectQuotesWithBackticks() {
        let dialect = SQLDialectDescriptor(
            identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
            regexSyntax: .regexp, booleanLiteralStyle: .numeric,
            likeEscapeStyle: .implicit, paginationStyle: .limit
        )
        let builder = TableQueryBuilder(
            databaseType: .mysql, dialect: dialect, pagination: .offset,
            dialectQuote: quoteIdentifierFromDialect(dialect)
        )
        let query = builder.buildBaseQuery(tableName: "a`\u{301}b", limit: 10, offset: 0)
        #expect(Array(query.unicodeScalars).starts(with: Array("SELECT * FROM `a``\u{301}b`".unicodeScalars)))
    }
}

private final class SQLWritingDriver: PluginDriverStub, @unchecked Sendable {
    var wasAsked = false
    var wasCounted = false

    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func ping() async throws {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func buildFilteredQuery(
        table: String,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        wasAsked = true
        return "plugin"
    }

    func fetchFilteredRowCount(table: String, queryFilters: [PluginQueryFilter], logicMode: String) async throws -> Int? {
        wasCounted = true
        return 1
    }

    func fetchExactRowCount(
        table: String,
        schema: String?,
        queryFilters: [PluginQueryFilter],
        logicMode: String
    ) async throws -> Int? {
        wasCounted = true
        return 1
    }
}

struct TableQueryBuilderRefusedConditionTests {
    private static let mysqlDialect = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private static let refused = TableFilter.rawCondition("status = 'a' -- temp")
    private static let column = TableFilter(columnName: "name", value: "Alice")

    private let builder = TableQueryBuilder(
        databaseType: .mysql, dialect: Self.mysqlDialect, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
    )

    @Test("A refused raw condition fails the query rather than running it unfiltered")
    func refusedRawConditionFailsQuery() {
        #expect(builder.buildFilteredQuery(tableName: "users", filters: [Self.refused]) == nil)
        #expect(builder.buildFilteredQuery(tableName: "users", filters: [Self.column, Self.refused]) == nil)
        #expect(builder.buildFilteredCountQuery(tableName: "users", filters: [Self.refused]) == nil)
    }

    @Test("A refused raw condition that is switched off does not stop the query")
    func disabledRefusedConditionIsIgnored() throws {
        var off = Self.refused
        off.isEnabled = false

        let query = try #require(builder.buildFilteredQuery(tableName: "users", filters: [Self.column, off]))
        #expect(query.contains("\"name\" = 'Alice'"))
        #expect(!query.contains("temp"))
    }

    @Test("A driver that writes its own SQL is never handed a refused raw condition")
    func sqlDriverNeverSeesRefusedCondition() {
        let driver = SQLWritingDriver()
        let builder = TableQueryBuilder(
            databaseType: .mssql, pluginDriver: driver, dialect: Self.mysqlDialect,
            pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
        )

        #expect(builder.buildFilteredQuery(tableName: "users", filters: [Self.refused]) == nil)
        #expect(!driver.wasAsked)
        #expect(builder.buildFilteredQuery(tableName: "users", filters: [Self.column]) == "plugin")
    }

    @Test("The reader is told why a raw condition was refused")
    func refusalMessageNamesTheReason() {
        #expect(FilterSQLGenerator.refusalMessage(for: [Self.refused], databaseType: .mysql) != nil)
        #expect(FilterSQLGenerator.refusalMessage(for: [Self.column], databaseType: .mysql) == nil)
    }

    @Test("A raw condition that closes its parentheses to start a statement never reaches a SQL Server driver", arguments: [
        "1=1);WITH doomed AS (SELECT * FROM users) DELETE FROM doomed;--",
        "1=1) DELETE FROM users WHERE (1=1",
        "1=1)\nGO\nDELETE FROM users WHERE (1=1",
        "name = 'x",
    ])
    func escapingConditionNeverReachesDriver(condition: String) {
        let driver = SQLWritingDriver()
        let builder = TableQueryBuilder(
            databaseType: .mssql, pluginDriver: driver, dialect: Self.mysqlDialect,
            pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
        )
        let raw = TableFilter.rawCondition(condition)

        #expect(builder.buildFilteredQuery(tableName: "users", filters: [raw]) == nil)
        #expect(!driver.wasAsked)
    }

    @Test("A comparison on a real column named __RAW__ is written by the host, never by a driver")
    func sentinelNamedColumnNeverReachesDriver() async throws {
        let driver = SQLWritingDriver()
        let builder = TableQueryBuilder(
            databaseType: .mysql, pluginDriver: driver, dialect: Self.mysqlDialect,
            pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
        )
        let cell = TableFilter(columnName: TableFilter.rawSQLColumn, value: "(SELECT 1)")

        let query = try #require(builder.buildFilteredQuery(tableName: "notes", filters: [cell]))
        #expect(!driver.wasAsked)
        #expect(query.contains("\"__RAW__\" = '(SELECT 1)'"))

        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mysql), pluginDriver: driver)
        let count = try await adapter.fetchFilteredRowCount(table: "notes", filters: [cell], logicMode: .and)
        #expect(count == nil)
        #expect(!driver.wasCounted)
    }

    // A SQL Server driver from before this rule answers a regex with `LIKE '%…%'`, other rows than the pattern names.
    @Test("A regex on an engine without one is refused before the driver could write it as contains", arguments: [
        DatabaseType.mssql, .sqlite,
    ])
    func unsupportedRegexNeverReachesDriver(databaseType: DatabaseType) async throws {
        let driver = SQLWritingDriver()
        let dialect = try #require(PluginMetadataRegistry.shared.snapshot(for: databaseType)?.editor.sqlDialect)
        let builder = TableQueryBuilder(
            databaseType: databaseType, pluginDriver: driver, dialect: dialect,
            pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
        )
        let regex = TableFilter(columnName: "name", filterOperator: .regex, value: "^a.c$")

        #expect(builder.buildFilteredQuery(tableName: "users", filters: [Self.column, regex]) == nil)
        #expect(!driver.wasAsked)
        #expect(builder.buildFilteredCountQuery(tableName: "users", filters: [regex]) == nil)
        let message = try #require(FilterSQLGenerator.refusalMessage(for: [regex], databaseType: databaseType))
        #expect(message.contains(databaseType.displayName))

        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: databaseType), pluginDriver: driver)
        #expect(try await adapter.fetchFilteredRowCount(table: "users", filters: [regex], logicMode: .and) == nil)
        #expect(!driver.wasCounted)

        var off = regex
        off.isEnabled = false
        #expect(builder.buildFilteredQuery(tableName: "users", filters: [Self.column, off]) == "plugin")
    }

    @Test("A regex still reaches a driver that writes one", arguments: ["PostgreSQL", "BigQuery", "Spanner", "SurrealDB"])
    func supportedRegexReachesDriver(typeId: String) {
        let regex = TableFilter(columnName: "name", filterOperator: .regex, value: "^a.c$")
        let builder = TableQueryBuilder(
            databaseType: DatabaseType(rawValue: typeId), pluginDriver: SQLWritingDriver(), dialect: Self.mysqlDialect,
            pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier
        )

        #expect(builder.buildFilteredQuery(tableName: "users", filters: [regex]) == "plugin")
        #expect(FilterSQLGenerator.refusalMessage(for: [regex], databaseType: DatabaseType(rawValue: typeId)) == nil)
    }

    @Test("BigQuery's regex reads the column as text and folds case with a flag")
    func bigQueryRegexSpelling() throws {
        let type = DatabaseType(rawValue: "BigQuery")
        let generator = FilterSQLGenerator(
            dialect: try #require(PluginMetadataRegistry.shared.snapshot(for: type)?.editor.sqlDialect), databaseType: type, stringEscapes: .googleSQL
        )
        func condition(_ isCaseSensitive: Bool) -> String? {
            generator.generateCondition(from: TableFilter(
                columnName: "code", filterOperator: .regex, value: #"^\d'"#, isCaseSensitive: isCaseSensitive
            ))
        }

        #expect(condition(true) == #"REGEXP_CONTAINS(CAST(`code` AS STRING), '^\\d\'')"#)
        #expect(condition(false) == #"REGEXP_CONTAINS(CAST(`code` AS STRING), '(?i)^\\d\'')"#)
    }

    @Test("A count never hands a SQL driver a raw condition the page would refuse")
    func countNeverSeesEscapingCondition() async throws {
        let driver = SQLWritingDriver()
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: driver)
        let raw = TableFilter.rawCondition("1=1);WITH doomed AS (SELECT * FROM users) DELETE FROM doomed;--")

        #expect(try await adapter.fetchFilteredRowCount(table: "users", filters: [raw], logicMode: .and) == nil)
        #expect(try await adapter.fetchExactRowCount(table: "users", schema: nil, filters: [raw], logicMode: .and) == nil)
        #expect(!driver.wasCounted)
    }
}

// Writes its own pages and spells its own window, as Oracle's driver does.
private final class PageAndWindowWritingDriver: PluginDriverStub, @unchecked Sendable {
    func quoteIdentifier(_ name: String) -> String { "\"\(name)\"" }

    func buildFilteredQuery(
        table: String,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        "plugin"
    }

    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String? {
        WindowingDriverStub.window(statement, columns: columns, limit: limit, offset: offset)
    }
}

struct TableQueryBuilderDriverWindowTests {
    private static let dialect = SQLDialectDescriptor(
        identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private static let byIdDescending = SortState(
        columns: [SortColumn(columnIndex: 0, direction: .descending, columnName: "ID")], source: .user
    )

    private static let columns = ["ID", TableFilter.rawSQLColumn]
    private static let rawNamedColumn = TableFilter(columnName: TableFilter.rawSQLColumn, value: "(SELECT 1)")

    private static func builder(
        plugin: (any PluginDatabaseDriver)? = nil,
        session: (any DatabaseDriver)? = nil,
        pagination: PaginationCapability = .offset
    ) -> TableQueryBuilder {
        TableQueryBuilder(
            databaseType: .postgresql, pluginDriver: plugin, dialect: dialect, pagination: pagination,
            dialectQuote: SQLEscaping.quoteIdentifier, sessionDriver: session
        )
    }

    private static func rawColumnPage(_ builder: TableQueryBuilder, window: Bool = true) -> String? {
        builder.buildFilteredQuery(
            tableName: "NOTES", filters: [rawNamedColumn], sortState: byIdDescending, columns: columns,
            limit: 200, offset: 2_000, window: window
        )
    }

    @Test("A page the host writes past a driver that writes its own takes the driver's window at its offset")
    func hostWrittenPageTakesTheWindow() throws {
        let builder = Self.builder(plugin: PageAndWindowWritingDriver())
        #expect(builder.buildFilteredQuery(tableName: "NOTES", filters: [TableFilter(columnName: "ID", value: "1")]) == "plugin")

        let ordered = try #require(Self.rawColumnPage(builder, window: false))
        #expect(ordered.contains("\"__RAW__\" = '(SELECT 1)'"))
        #expect(ordered.hasSuffix(" ORDER BY \"ID\" DESC"))
        #expect(Self.rawColumnPage(builder) == WindowingDriverStub.window(
            ordered, columns: Self.columns, limit: 200, offset: 2_000
        ))
    }

    @Test("A driver that leaves the window to the app keeps the dialect's page")
    func driverWithoutAWindowKeepsTheDialectsPage() throws {
        let builder = Self.builder(plugin: WindowingDriverStub(windows: false))
        let ordered = try #require(Self.rawColumnPage(builder, window: false))
        #expect(Self.rawColumnPage(builder) == ordered + " LIMIT 200 OFFSET 2000")
    }

    @Test("A driver that builds no queries still windows the page through the session")
    func sessionDriverWindowsThePage() {
        let session = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: WindowingDriverStub()
        )
        #expect(Self.builder(session: session).buildBaseQuery(
            tableName: "users", columns: ["id", "name"], limit: 50, offset: 100
        ) == WindowingDriverStub.window("SELECT * FROM \"users\"", columns: ["id", "name"], limit: 50, offset: 100))
    }

    @Test("A session driver that leaves the window to the app keeps LIMIT")
    func sessionDriverWithoutAWindowKeepsLimit() {
        let session = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: WindowingDriverStub(windows: false)
        )
        #expect(Self.builder(session: session).buildBaseQuery(
            tableName: "users", columns: ["id", "name"], limit: 50, offset: 100
        ) == "SELECT * FROM \"users\" LIMIT 50 OFFSET 100")
    }

    @Test("An engine that cannot seek asks for its leading rows only")
    func leadingRowsOnlyAsksForNoOffset() {
        let builder = Self.builder(plugin: WindowingDriverStub(), pagination: .leadingRowsOnly(maximumRows: 1_000))
        #expect(builder.buildBaseQuery(tableName: "users", limit: 5_000, offset: 200)
            == WindowingDriverStub.window("SELECT * FROM \"users\"", limit: 1_000))
    }

    @Test("A deferred value's length and head are named among the page's columns")
    func unloadedValuesNameTheirTrailingColumns() throws {
        let types: [String: ColumnType] = ["id": .integer(rawType: "integer"), "body": .text(rawType: "text")]
        let plan = try #require(UnloadedValuePlan.resolve(
            selectedColumns: ["id", "body"], columnTypes: types, primaryKeys: ["id"],
            functions: .postgreSQL, inlineByteLimit: 1_024
        ))
        let builder = Self.builder(plugin: WindowingDriverStub())
        func page(window: Bool) -> String {
            builder.buildBaseQuery(
                tableName: "posts", columns: ["id", "body"], selectColumns: ["id", "body"],
                unloadedValues: plan, limit: 200, offset: 400, window: window
            )
        }

        #expect(page(window: true) == WindowingDriverStub.window(
            page(window: false),
            columns: ["id", "body", "__tablepro_byte_length_1", "__tablepro_head_1"],
            limit: 200,
            offset: 400
        ))
    }
}
