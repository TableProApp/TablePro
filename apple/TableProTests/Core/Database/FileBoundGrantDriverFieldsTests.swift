//
//  FileBoundGrantDriverFieldsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProPluginKit
import Testing

private final class DuckDBDriverBeforeFileAccess: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "DuckDB Driver"
    static let pluginVersion = "1.3.0"
    static let pluginDescription = "DuckDB as it shipped before the Allow File Access field"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "DuckDB"
    static let databaseDisplayName = "DuckDB"
    static let iconName = "duckdb-icon"
    static let defaultPort = 9_494
    static let connectionMode: ConnectionMode = .apiOnly
    static let additionalConnectionFields: [ConnectionField] = (
        PluginMetadataRegistry.shared.curatedSnapshot(for: .duckdb)?.connection.additionalConnectionFields ?? []
    ).filter { $0.id != "duckdbAllowFileAccess" }

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        FakeMSSQLPluginDriver()
    }
}

extension GlobalStateSuites {
    @MainActor
    struct DuckDBDriverBeforeFileAccessTests {
        private func withOlderDriver(_ body: () async throws -> Void) async rethrows {
            let typeId = DuckDBDriverBeforeFileAccess.databaseTypeId
            let previous = PluginManager.shared.driverPlugins[typeId]
            PluginManager.shared.driverPlugins[typeId] = DuckDBDriverBeforeFileAccess()
            defer { PluginManager.shared.driverPlugins[typeId] = previous }
            try await body()
        }

        @Test("An installed driver from before the setting opens the file access was given for, and no other")
        func olderDriverOpensOnlyTheAllowedFile() async throws {
            let grant = FileBoundGrant.duckDBFileAccess
            let allowed = grant.setting(true, for: "/data/a.duckdb", in: ["duckdbMode": "local", "duckdbFilePath": "/data/a.duckdb"])
            let moved = allowed.merging(["duckdbFilePath": "/data/b.duckdb"]) { $1 }
            func makeDriver(_ fields: [String: String]) async throws {
                let connection = DatabaseConnection(name: "Sales", type: .duckdb, additionalFields: fields)
                _ = try await DatabaseDriverFactory.createDriver(for: connection, awaitPlugins: true)
            }

            try await withOlderDriver {
                await #expect(throws: DriverSettingNotSupportedError.self) { try await makeDriver(moved) }
                await #expect(throws: Never.self) { try await makeDriver(allowed) }
            }
        }
    }
}

@MainActor
struct FileBoundGrantDriverFieldsTests {
    private static let file = "/data/a.duckdb"
    private static let other = "/data/b.duckdb"

    private func duckDB(_ fields: [String: String], database: String = "") -> DatabaseConnection {
        DatabaseConnection(name: "Sales", database: database, type: .duckdb, additionalFields: fields)
    }

    private func given(to connection: DatabaseConnection) -> [String: String] {
        DatabaseDriverFactory.driverFields(
            prepared: connection.additionalFields, source: connection.additionalFields, for: connection
        )
    }

    @Test("A driver gets file access only for the file it was given for")
    func duckDBIsBoundToItsFile() {
        let on = FileBoundGrant.duckDBFileAccess.setting(true, for: Self.file, in: ["duckdbFilePath": Self.file])
        let moved = on.merging(["duckdbFilePath": Self.other]) { $1 }

        #expect(given(to: duckDB(on))["duckdbAllowFileAccess"] == "true")
        #expect(given(to: duckDB(moved))["duckdbAllowFileAccess"] == "false")
        #expect(given(to: duckDB(["duckdbFilePath": Self.file, "duckdbAllowFileAccess": "true"]))["duckdbAllowFileAccess"] == "false")
        #expect(given(to: duckDB(on))["duckdbFileAccessPath"] == nil)
    }

    @Test("A file only `database` names holds access too, until the Mac's own field names another")
    func databaseNamesTheFile() {
        let on = FileBoundGrant.duckDBFileAccess.setting(true, for: Self.file, in: [:])
        let moved = on.merging(["duckdbFilePath": Self.other]) { $1 }

        #expect(given(to: duckDB(on, database: Self.file))["duckdbAllowFileAccess"] == "true")
        #expect(given(to: duckDB(on, database: Self.other))["duckdbAllowFileAccess"] == "false")
        #expect(given(to: duckDB(moved, database: Self.file))["duckdbAllowFileAccess"] == "false")
    }

    @Test("A stored value the merge brings back is still checked against the file")
    func mergeDoesNotBringItBack() {
        let effective = duckDB([
            "duckdbFilePath": Self.other, "duckdbAllowFileAccess": "true", "duckdbFileAccessPath": Self.file,
        ])
        let checked = ["duckdbFilePath": Self.other, "duckdbAllowFileAccess": "false", "duckdbFileAccessPath": Self.file]

        let merged = DatabaseDriverFactory.mergeEffectiveAdditionalFields(
            prepared: checked, source: checked, effective: effective.additionalFields
        )
        let fields = DatabaseDriverFactory.driverFields(prepared: checked, source: checked, for: effective)

        #expect(merged["duckdbAllowFileAccess"] == "true")
        #expect(fields["duckdbAllowFileAccess"] == "false")
        #expect(fields["duckdbFileAccessPath"] == nil)
    }

    @Test("A file the merge puts in place of the stored one is the file that counts")
    func substitutedFileCounts() {
        let on = FileBoundGrant.duckDBFileAccess.setting(true, for: Self.file, in: ["duckdbFilePath": Self.file])
        let effective = duckDB(on.merging(["duckdbFilePath": Self.other]) { $1 })

        let fields = DatabaseDriverFactory.driverFields(prepared: on, source: on, for: effective)

        #expect(fields["duckdbFilePath"] == Self.other)
        #expect(fields["duckdbAllowFileAccess"] == "false")
    }

    @Test("Ledger plugins run only for the ledger they were turned on for")
    func beancountIsBoundToItsLedger() {
        let on = FileBoundGrant.beancountLedgerPlugins.setting(true, for: "/books/a.beancount", in: [:])
        func ledger(_ path: String, _ fields: [String: String]) -> DatabaseConnection {
            DatabaseConnection(name: "Books", database: path, type: .beancount, additionalFields: fields)
        }

        #expect(given(to: ledger("/books/a.beancount", on)) == ["beancountRunLedgerPlugins": "true"])
        #expect(given(to: ledger("/books/b.beancount", on)) == ["beancountRunLedgerPlugins": "false"])
        #expect(given(to: ledger("/books/a.beancount", ["beancountRunLedgerPlugins": "true"]))
            == ["beancountRunLedgerPlugins": "false"])
    }

    @Test("Other engines get their fields untouched")
    func otherEnginesAreUntouched() {
        let sqlite = DatabaseConnection(name: "App", database: Self.file, type: .sqlite, additionalFields: ["kept": "1"])
        #expect(given(to: sqlite) == ["kept": "1"])
    }
}
