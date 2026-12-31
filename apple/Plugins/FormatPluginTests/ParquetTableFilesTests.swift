//
//  ParquetTableFilesTests.swift
//  FormatPluginTests
//

import Foundation
import TableProPluginKit
import Testing

struct ParquetTableFilesTests {
    private func names(_ tables: [(database: String, name: String)]) -> [String] {
        ParquetTableFiles.files(
            for: tables.map { PluginExportTable(name: $0.name, databaseName: $0.database, tableType: "table") },
            destination: URL(fileURLWithPath: "/tmp/dump.parquet")
        ).map(\.lastPathComponent)
    }

    @Test("One table takes the chosen name, several are named after their table")
    func namesFollowTheTables() {
        #expect(names([("public", "users")]) == ["dump.parquet"])
        #expect(names([("public", "users"), ("audit", "orders")]) == ["dump.users.parquet", "dump.orders.parquet"])
    }

    @Test("Tables whose names meet in one file name each get a file of their own")
    func sharedNamesAreKeptApart() {
        #expect(names([("public", "users"), ("audit", "Users"), ("public", "orders")])
            == ["dump.public.users.parquet", "dump.audit.Users.parquet", "dump.orders.parquet"])
        #expect(names([("", "a/b"), ("", "a_b")]) == ["dump.a_b.parquet", "dump.a_b 2.parquet"])
    }
}
