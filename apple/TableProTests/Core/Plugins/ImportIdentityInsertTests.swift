//
//  ImportIdentityInsertTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class IdentityTableDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private let kind: IdentityKind
    private let columnsFail: Bool

    init(kind: IdentityKind = .always, columnsFail: Bool = false) {
        self.kind = kind
        self.columnsFail = columnsFail
    }

    var events: [String] { lock.withLock { log } }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        if columnsFail { throw PluginImportError.importFailed("catalog") }
        return [PluginColumnInfo(name: "id", dataType: "int", identityKind: kind), PluginColumnInfo(name: "name", dataType: "text")]
    }

    func execute(query: String) async throws -> PluginQueryResult {
        lock.withLock { log.append(query) }
        return .empty
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        lock.withLock { log.append(query) }
        return .empty
    }
}

struct ImportIdentityInsertTests {
    private static let on = "SET IDENTITY_INSERT \"people\" ON"
    private static let off = "SET IDENTITY_INSERT \"people\" OFF"
    private static let named: [String: PluginCellValue] = ["id": .text("7"), "name": .text("a")]
    private static let unnamed: [String: PluginCellValue] = ["name": .text("b")]

    private func write(
        _ batches: [[[String: PluginCellValue]]],
        to driver: IdentityTableDriver,
        type: DatabaseType,
        mapping: [String: String] = ["id": "id", "name": "name"],
        holdsSession: Bool = true
    ) async throws {
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: driver)
        try await IdentityInsertSession.withSession(on: adapter) { session in
            let sink = ImportDataSinkAdapter(
                driver: adapter,
                databaseType: type,
                targetTable: "people",
                columnMapping: mapping,
                sourceFields: Set(mapping.keys),
                identityInsert: holdsSession ? session : nil
            )
            for batch in batches { try await sink.insertRows(batch) }
            await sink.closeIdentityInsert()
        }
    }

    private func kinds(_ driver: IdentityTableDriver) -> [String] {
        driver.events.map { $0.hasPrefix("INSERT") ? "INSERT" : $0 }
    }

    @Test("Two batches share one ON and one OFF", arguments: [DatabaseType.mssql, .dameng])
    func batchesShareOneScope(type: DatabaseType) async throws {
        let driver = IdentityTableDriver()

        try await write([[Self.named], [Self.named]], to: driver, type: type)

        #expect(kinds(driver) == [Self.on, "INSERT", "INSERT", Self.off])
    }

    // SQL Server refuses an INSERT that leaves the identity column out while the setting is on.
    @Test("A row that leaves the identity column out is written with the setting off")
    func rowsWithoutTheColumnAreWrittenOutside() async throws {
        let driver = IdentityTableDriver()

        try await write([[Self.named, Self.unnamed, Self.named]], to: driver, type: .mssql)

        #expect(kinds(driver) == [Self.on, "INSERT", Self.off, "INSERT", Self.on, "INSERT", Self.off])
    }

    @Test("A file that does not write the identity column turns nothing on")
    func unmappedColumnTurnsNothingOn() async throws {
        let driver = IdentityTableDriver()

        try await write([[Self.unnamed]], to: driver, type: .mssql, mapping: ["name": "name"])

        #expect(kinds(driver) == ["INSERT"])
    }

    @Test("A sink nobody gave a session turns nothing on")
    func sinkWithoutASessionTurnsNothingOn() async throws {
        let driver = IdentityTableDriver()

        try await write([[Self.named]], to: driver, type: .mssql, holdsSession: false)

        #expect(kinds(driver) == ["INSERT"])
    }

    @Test("A column read that fails stops an import before it deletes the existing rows", arguments: [
        DatabaseType.mssql, .dameng
    ])
    func failedColumnReadKeepsTheRows(type: DatabaseType) async throws {
        let driver = IdentityTableDriver(columnsFail: true)
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: driver)

        await #expect(throws: PluginImportError.self) {
            try await IdentityInsertSession.withSession(on: adapter) { session in
                let sink = ImportDataSinkAdapter(
                    driver: adapter, databaseType: type, targetTable: "people",
                    columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"], identityInsert: session
                )
                try await sink.deleteAllRowsFromTargetTable()
            }
        }

        #expect(driver.events.isEmpty)
    }

    @Test("PostgreSQL's form goes into the INSERT of a GENERATED ALWAYS column only", arguments: [
        IdentityKind.always, .byDefault
    ])
    func postgresOverrides(kind: IdentityKind) async throws {
        let driver = IdentityTableDriver(kind: kind)

        try await write([[Self.named]], to: driver, type: .postgresql)

        #expect(driver.events.count == 1)
        #expect(driver.events.first?.contains(" OVERRIDING SYSTEM VALUE VALUES ") == (kind == .always))
    }
}
