//
//  SQLExportIdentityInsertTests.swift
//  FormatPluginTests
//

import Foundation
import TableProPluginKit
import Testing

// DM8 8.1 refuses an explicit identity value with -2723 unless IDENTITY_INSERT is on and the INSERT names its columns.
struct SQLExportIdentityInsertTests {
    private final class IdentityDataSource: PluginExportDataSource, @unchecked Sendable {
        let databaseTypeId: String
        private let identityKind: IdentityKind?

        init(databaseTypeId: String, identityKind: IdentityKind? = .always) {
            self.databaseTypeId = databaseTypeId
            self.identityKind = identityKind
        }

        func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
            AsyncThrowingStream { continuation in
                continuation.yield(.header(PluginStreamHeader(columns: ["ID", "NAME"], columnTypeNames: ["INT", "VARCHAR"])))
                continuation.yield(.rows([[.text("1"), .text("a")], [.text("2"), .text("b")]]))
                continuation.finish()
            }
        }

        func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
            [
                "ORDERS": [
                    PluginColumnInfo(name: "ID", dataType: "INT", isNullable: false, identityKind: identityKind),
                    PluginColumnInfo(name: "NAME", dataType: "VARCHAR(10)"),
                ],
            ]
        }

        func fetchTableDDL(table: String, databaseName: String) async throws -> String {
            #"CREATE TABLE "ORDERS" ("ID" INT IDENTITY(1, 1) NOT NULL, "NAME" VARCHAR(10))"#
        }

        func execute(query: String) async throws -> PluginQueryResult {
            PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
        }

        func quoteIdentifier(_ identifier: String) -> String {
            "\"\(identifier.replacingOccurrences(of: "\"", with: "\"\""))\""
        }

        func escapeStringLiteral(_ value: String) -> String {
            value.replacingOccurrences(of: "'", with: "''")
        }

        func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
    }

    private let orders = PluginExportTable(
        name: "ORDERS",
        databaseName: "",
        tableType: PluginExportObjectKind.table.rawValue,
        optionValues: [true, true, true],
        schema: nil,
        kind: .table)

    private func dump(_ dataSource: IdentityDataSource) async throws -> String {
        try await SQLExportHarness.shared.dump(tables: [orders], dataSource: dataSource).text
    }

    private func occurrences(of needle: String, in text: String) -> Int {
        text.components(separatedBy: needle).count - 1
    }

    @Test("A Dameng dump opens IDENTITY_INSERT before the table's rows and closes it after them")
    func damengWrapsTheRowsInIdentityInsert() async throws {
        let dump = try await dump(IdentityDataSource(databaseTypeId: "Dameng"))

        let on = #"SET IDENTITY_INSERT "ORDERS" ON;"#
        let off = #"SET IDENTITY_INSERT "ORDERS" OFF;"#
        #expect(dump.contains(on + "\n" + #"INSERT INTO "ORDERS" ("ID", "NAME") VALUES"#))
        #expect(occurrences(of: on, in: dump) == 1)
        #expect(occurrences(of: off, in: dump) == 1)
        let lastInsert = try #require(dump.range(of: "INSERT INTO", options: .backwards))
        let close = try #require(dump.range(of: off))
        #expect(lastInsert.upperBound < close.lowerBound)
        #expect(!dump.components(separatedBy: "\n").contains("GO"))
    }

    @Test("A Dameng table without an identity column gets no IDENTITY_INSERT")
    func damengTableWithoutIdentityIsNotWrapped() async throws {
        let dump = try await dump(IdentityDataSource(databaseTypeId: "Dameng", identityKind: nil))
        #expect(dump.contains(#"INSERT INTO "ORDERS" ("ID", "NAME") VALUES"#))
        #expect(!dump.contains("IDENTITY_INSERT"))
    }

    @Test("An engine without IDENTITY_INSERT never gets one")
    func otherEnginesAreNotWrapped() async throws {
        for typeId in ["Oracle", "MySQL"] {
            let dump = try await dump(IdentityDataSource(databaseTypeId: typeId))
            #expect(!dump.contains("IDENTITY_INSERT"), "\(typeId)")
        }
    }
}
