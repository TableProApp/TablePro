import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ForeignKeyPreviewQueryTests {
    private func dialect(
        paginationStyle: SQLDialectDescriptor.PaginationStyle,
        offsetFetchOrderBy: String = "ORDER BY (SELECT NULL)"
    ) -> SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: "\"",
            keywords: [],
            functions: [],
            dataTypes: [],
            paginationStyle: paginationStyle,
            offsetFetchOrderBy: offsetFetchOrderBy
        )
    }

    @Test("A LIMIT dialect gets LIMIT 1")
    func limitDialect() {
        #expect(ForeignKeyPreviewQuery.limitClause(dialect: dialect(paginationStyle: .limit)) == "LIMIT 1")
    }

    @Test("An unknown dialect falls back to LIMIT rather than to nothing")
    func missingDialectFallsBackToLimit() {
        #expect(ForeignKeyPreviewQuery.limitClause(dialect: nil) == "LIMIT 1")
    }

    /// T-SQL parses OFFSET/FETCH as part of ORDER BY, so the clause on its own is Msg 102 and the
    /// popover reported it as a missing row on every SQL Server connection.
    @Test("An OFFSET/FETCH dialect carries its ORDER BY filler")
    func offsetFetchCarriesOrderBy() {
        let clause = ForeignKeyPreviewQuery.limitClause(dialect: dialect(paginationStyle: .offsetFetch))
        #expect(clause == "ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 1 ROWS ONLY")
    }

    @Test("A dialect that declares no filler emits OFFSET/FETCH alone")
    func offsetFetchWithoutFillerOmitsOrderBy() {
        let clause = ForeignKeyPreviewQuery.limitClause(
            dialect: dialect(paginationStyle: .offsetFetch, offsetFetchOrderBy: "")
        )
        #expect(clause == "OFFSET 0 ROWS FETCH NEXT 1 ROWS ONLY")
    }

    @Test("The statement puts the pagination clause last")
    func statementEndsWithTheClause() {
        let sql = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "[dbo].[customers]",
            quotedColumn: "[id]",
            escapedValue: "42",
            stringLiteralPrefix: "",
            dialect: dialect(paginationStyle: .offsetFetch)
        )
        #expect(
            sql == "SELECT * FROM [dbo].[customers] WHERE [id] = '42' "
                + "ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 1 ROWS ONLY"
        )
    }

    @Test("The value arrives already escaped and is not escaped again")
    func escapedValueIsUsedVerbatim() {
        let sql = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "\"users\"",
            quotedColumn: "\"name\"",
            escapedValue: "O''Brien",
            stringLiteralPrefix: "",
            dialect: dialect(paginationStyle: .limit)
        )
        #expect(sql == "SELECT * FROM \"users\" WHERE \"name\" = 'O''Brien' LIMIT 1")
    }

    @Test("A referenced row names its columns where `*` would leave some out")
    func columnsReplaceTheStar() {
        let sql = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "`users`",
            quotedColumn: "`id`",
            escapedValue: "42",
            stringLiteralPrefix: "",
            dialect: dialect(paginationStyle: .limit),
            columns: "`my_row_id`, `id`"
        )
        #expect(sql == "SELECT `my_row_id`, `id` FROM `users` WHERE `id` = '42' LIMIT 1")
    }

    @Test("A driver that knows its server's release spells the one-row window")
    func driverWindowsTheRow() {
        let sql = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "\"HR\".\"DEPT\"",
            quotedColumn: "\"DEPT_ID\"",
            escapedValue: "10",
            stringLiteralPrefix: "",
            dialect: dialect(paginationStyle: .offsetFetch, offsetFetchOrderBy: ""),
            driver: WindowingDriverStub()
        )
        #expect(sql == WindowingDriverStub.window("SELECT * FROM \"HR\".\"DEPT\" WHERE \"DEPT_ID\" = '10'", limit: 1))
    }

    @Test("A driver that leaves the window to the app gets the dialect's clause", arguments: [
        SQLDialectDescriptor.PaginationStyle.limit, .offsetFetch,
    ])
    func driverWithoutAWindowKeepsTheClause(style: SQLDialectDescriptor.PaginationStyle) {
        let routed = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "[dbo].[customers]",
            quotedColumn: "[id]",
            escapedValue: "42",
            stringLiteralPrefix: "",
            dialect: dialect(paginationStyle: style),
            driver: WindowingDriverStub(windows: false)
        )
        let unrouted = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "[dbo].[customers]",
            quotedColumn: "[id]",
            escapedValue: "42",
            stringLiteralPrefix: "",
            dialect: dialect(paginationStyle: style)
        )
        #expect(routed == unrouted)
    }

    /// A plain literal is a `varchar` on SQL Server, so a key holding non-Latin text matched the
    /// row whose own text the server had already damaged, and the popover reported the real row as
    /// missing.
    @Test("The key literal carries the engine's prefix")
    func keyLiteralCarriesThePrefix() {
        let sql = ForeignKeyPreviewQuery.singleRow(
            quotedTable: "[dbo].[customers]",
            quotedColumn: "[name]",
            escapedValue: "日本語",
            stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(.mssql),
            dialect: dialect(paginationStyle: .offsetFetch)
        )
        #expect(sql.contains("[name] = N'日本語'"))
    }
}
