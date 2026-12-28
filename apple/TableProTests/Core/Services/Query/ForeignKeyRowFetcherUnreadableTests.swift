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

@MainActor
struct ForeignKeyRowKeyTests {
    private func reference(tenant: PluginCellValue?) -> JSONForeignKeyRef {
        JSONForeignKeyRef(
            column: "day", referencedTable: "days", referencedSchema: nil, referencedColumn: "d", columnTypeName: "DATE",
            siblings: [.init(column: "tenant_id", referencedColumn: "tenant", columnTypeName: "NUMBER", value: tenant)]
        )
    }

    private func parts(_ tenant: PluginCellValue?, _ type: DatabaseType = .oracle) throws -> [ForeignKeyRowFetcher.KeyPart] {
        try ForeignKeyRowFetcher.keyParts(of: reference(tenant: tenant), value: "2024-01-31", databaseType: type)
    }

    @Test("Every column of the constraint is looked up with its own value and type")
    func wholeKey() throws {
        #expect(try parts(.text("3")) == [
            .init(referencedColumn: "d", columnTypeName: "DATE", value: "2024-01-31"),
            .init(referencedColumn: "tenant", columnTypeName: "NUMBER", value: "3")
        ])
    }

    @Test("A key with a column that is NULL, not in the result, binary or unreadable looks up no row")
    func incompleteKeys() {
        typealias Failure = ForeignKeyRowFetcher.FetchFailure
        #expect(throws: Failure.nullKeyColumn("tenant_id")) { try parts(.some(.null)) }
        #expect(throws: Failure.missingKeyColumn("tenant_id")) { try parts(.none) }
        #expect(throws: Failure.binaryKeyColumn("tenant_id")) { try parts(.bytes(Data([1]))) }
        #expect(throws: Failure.unreadableKey) { try parts(.text("A\u{FFFD}"), .mssql) }
    }

    @Test("A key that lacks a column says which, and offers no retry")
    func incompleteKeyMessage() {
        let failure = ForeignKeyReadFailure(
            table: "days", error: ForeignKeyRowFetcher.FetchFailure.missingKeyColumn("tenant_id")
        )
        #expect(failure.message.contains("tenant_id"))
        #expect(!failure.canRetry)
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
