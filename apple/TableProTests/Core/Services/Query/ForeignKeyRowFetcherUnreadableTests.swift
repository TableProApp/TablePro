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

struct ForeignKeyLookupUnreadableTests {
    @Test("The picker leaves out a SQL Server parent whose key reads U+FFFD")
    func sqlServerKeyIsLeftOut() {
        let result = QueryResult(
            columns: ["code", "name"],
            columnTypes: [.text(rawType: "varchar"), .text(rawType: "varchar")],
            rows: [[.text("A\u{FFFD}"), .text("first")], [.text("B"), .text("second")]],
            rowsAffected: 0,
            executionTime: 0,
            error: nil
        )
        let key = ForeignKeyLookupColumn(name: "code", type: .text(rawType: "varchar"))
        let labels = [ForeignKeyLookupColumn(name: "name", type: .text(rawType: "varchar"))]
        #expect(ForeignKeyLookupService.rows(from: result, key: key, labels: labels, databaseType: .mssql).map { $0.key } == ["B"])
        #expect(ForeignKeyLookupService.rows(from: result, key: key, labels: labels, databaseType: .postgresql).count == 2)
    }
}
