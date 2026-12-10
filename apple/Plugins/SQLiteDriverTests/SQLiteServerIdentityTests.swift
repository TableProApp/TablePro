import Foundation
import TableProPluginKit
import Testing

// A local file runs on the SQLite built into TablePro, so it reports a library, not a server.
struct SQLiteServerIdentityTests {
    private static func withDatabase(_ body: (SQLitePluginDriver) async throws -> Void) async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("sqlite-identity-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let driver = SQLitePluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "",
            database: directory.appendingPathComponent("app.sqlite").path
        ))
        try await driver.connect()
        defer { driver.disconnect() }
        try await body(driver)
    }

    @Test("A local file reports the SQLite library it runs on")
    func localFileIsALibrary() async throws {
        try await Self.withDatabase { driver in
            let version = try #require(driver.serverVersion)
            #expect(driver.serverIdentity == PluginServerIdentity(product: "SQLite", version: version, kind: .library))
            #expect(version.first?.isNumber == true)
        }
    }

    @Test("A table reports no engine: SQLite has one storage engine, and its name is the product's")
    func tableHasNoEngine() async throws {
        try await Self.withDatabase { driver in
            _ = try await driver.execute(query: "CREATE TABLE orders (id INTEGER PRIMARY KEY)")
            let single = try await driver.fetchTableMetadata(table: "orders", schema: nil)
            let bulk = try await driver.fetchAllTableMetadata(schema: nil)
            #expect(single.engine == nil)
            #expect(bulk["orders"]?.engine == nil)
        }
    }
}
