//
//  ForeignKeyRowFetcherUnreadableTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct ForeignKeyRowFetcherUnreadableTests {
    private let reference = JSONForeignKeyRef(
        column: "artist_code", referencedTable: "artists", referencedSchema: "dbo", referencedColumn: "code"
    )

    @Test("A SQL Server key read with U+FFFD looks up no row")
    func sqlServerKey() async {
        let scope = DatabaseScope(connectionId: UUID(), database: "shop", schema: "dbo")
        await #expect(throws: ForeignKeyRowFetcher.FetchFailure.unreadableKey) {
            try await ForeignKeyRowFetcher.fetch(
                origin: scope, databaseType: .mssql, reference: reference, value: "A\u{FFFD}"
            )
        }
        await #expect(throws: ForeignKeyRowFetcher.FetchFailure.noConnection) {
            try await ForeignKeyRowFetcher.fetch(
                origin: scope, databaseType: .postgresql, reference: reference, value: "A\u{FFFD}"
            )
        }
    }
}
