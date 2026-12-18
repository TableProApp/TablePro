//
//  RowGenerationReferenceSampleTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct RowGenerationReferenceSampleTests {
    private static func dialect(_ style: SQLDialectDescriptor.PaginationStyle) -> SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
            paginationStyle: style, offsetFetchOrderBy: ""
        )
    }

    private func sample(
        _ style: SQLDialectDescriptor.PaginationStyle,
        driver: (any PluginDatabaseDriver)?
    ) -> String {
        RowGenerationLiveSource.referenceSampleQuery(
            columns: ["DEPT_ID", "REGION"], quotedTable: "\"HR\".\"DEPT\"", limit: 10_000,
            dialect: Self.dialect(style), driver: driver, quote: { "\"\($0)\"" }
        )
    }

    @Test("A driver that knows its server's release windows the ordered sample")
    func driverWindowsTheSample() {
        #expect(sample(.offsetFetch, driver: WindowingDriverStub()) == WindowingDriverStub.window(
            "SELECT DISTINCT \"DEPT_ID\", \"REGION\" FROM \"HR\".\"DEPT\""
                + " WHERE \"DEPT_ID\" IS NOT NULL AND \"REGION\" IS NOT NULL ORDER BY \"DEPT_ID\", \"REGION\"",
            columns: ["DEPT_ID", "REGION"],
            limit: 10_000
        ))
    }

    @Test("An OFFSET FETCH dialect pages the sample when the driver leaves the window to the app")
    func offsetFetchFallback() {
        #expect(sample(.offsetFetch, driver: WindowingDriverStub(windows: false))
            == "SELECT DISTINCT \"DEPT_ID\", \"REGION\" FROM \"HR\".\"DEPT\""
            + " WHERE \"DEPT_ID\" IS NOT NULL AND \"REGION\" IS NOT NULL"
            + " ORDER BY \"DEPT_ID\", \"REGION\" OFFSET 0 ROWS FETCH NEXT 10000 ROWS ONLY")
    }

    @Test("A LIMIT dialect keeps LIMIT with no driver")
    func limitFallback() {
        #expect(sample(.limit, driver: nil)
            == "SELECT DISTINCT \"DEPT_ID\", \"REGION\" FROM \"HR\".\"DEPT\""
            + " WHERE \"DEPT_ID\" IS NOT NULL AND \"REGION\" IS NOT NULL"
            + " ORDER BY \"DEPT_ID\", \"REGION\" LIMIT 10000")
    }
}
