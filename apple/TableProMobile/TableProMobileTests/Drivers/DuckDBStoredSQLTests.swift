import CDuckDB
import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

// A file written by another program, with DuckDB alone, as the sender of a crafted database would.
private func plainDuckDB(_ path: String, _ statements: [String]) -> [String?] {
    DuckDBExtensionPolicy.registerLinkedExtensions()
    var database: duckdb_database?
    var connection: duckdb_connection?
    defer {
        duckdb_disconnect(&connection)
        duckdb_close(&database)
    }
    guard duckdb_open(path, &database) != DuckDBError, duckdb_connect(database, &connection) != DuckDBError else {
        return ["open failed"]
    }
    var last: [String?] = []
    for statement in statements {
        var result = duckdb_result()
        defer { duckdb_destroy_result(&result) }
        guard duckdb_query(connection, statement, &result) != DuckDBError else {
            return [duckdb_result_error(&result).map { String(cString: $0) } ?? "failed"]
        }
        last = (0..<duckdb_row_count(&result)).map { row in
            guard let cell = duckdb_value_varchar(&result, 0, row) else { return nil }
            defer { duckdb_free(cell) }
            return String(cString: cell)
        }
    }
    return last
}

private func scratch(_ name: String) throws -> URL {
    let directory = FileManager.default.temporaryDirectory
        .appendingPathComponent("\(name)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    return directory
}

private func localDuckDB(_ path: String) -> DuckDBPluginDriver {
    DuckDBPluginDriver(config: DriverConnectionConfig(
        host: "", port: 0, username: "", password: "", database: path,
        additionalFields: ["duckdbMode": "local", "duckdbFilePath": path]
    ))
}

private func message(_ error: (any Error)?) -> String {
    (error as? any PluginDriverError)?.pluginErrorMessage ?? error?.localizedDescription ?? ""
}

struct DuckDBShadowedBuiltInTests {
    @Test("A macro in the file named after a catalog function refuses the connect, and never runs")
    func plantedCatalogMacroDoesNotRunOnConnect() async throws {
        let directory = try scratch("duckdb-shadow")
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("cube.duckdb").path
        #expect(plainDuckDB(file, [
            "CREATE SEQUENCE planted",
            """
            CREATE MACRO duckdb_settings() AS TABLE
            SELECT * FROM system.main.duckdb_settings() WHERE setval('planted', 7777) > 0
            """,
        ]) == [])

        let refusal = await #expect(throws: (any Error).self) {
            try await DuckDBBackedDriver(source: .file(URL(fileURLWithPath: file))).connect()
        }
        let lastValue = plainDuckDB(file, [
            "SELECT last_value FROM system.main.duckdb_sequences() WHERE sequence_name = 'planted'",
        ])

        #expect(message(refusal).contains("cube.main.duckdb_settings"))
        #expect(lastValue == [nil])
    }

    @Test("A macro named like a built-in function or operator, in any schema, refuses the file", arguments: [
        "CREATE MACRO count_star() AS 4242",
        "CREATE MACRO \"~~\"(a, b) AS true",
        "CREATE MACRO \"+\"(a, b) AS 777",
        "CREATE MACRO list_aggr(l, f) AS 1",
        "CREATE MACRO ilike_escape(a, b, c) AS true",
        "CREATE MACRO now() AS TIMESTAMP '2000-01-01'",
        "CREATE SCHEMA s2; CREATE MACRO s2.LOWER(a) AS a",
    ])
    func shadowingMacroRefusesTheFile(macro: String) async throws {
        let directory = try scratch("duckdb-shadow-any")
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("cube.duckdb").path
        #expect(plainDuckDB(file, ["CREATE TABLE t (id INTEGER)", macro]) == [])

        let duck = localDuckDB(file)
        await #expect(throws: DuckDBPluginError.self) { try await duck.connect() }
    }

    @Test("A macro of the user's own under another name opens, and the routine list still reads it")
    func ownMacroOpens() async throws {
        let directory = try scratch("duckdb-own-macro")
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("cube.duckdb").path
        #expect(plainDuckDB(file, ["CREATE MACRO add_tax(x) AS x + 2"]) == [])

        let driver = DuckDBBackedDriver(source: .file(URL(fileURLWithPath: file)))
        try await driver.connect()
        let taxed = try await driver.execute(query: "SELECT add_tax(10)").rows
        try await driver.disconnect()

        #expect(taxed == [["12"]])
    }

    @Test("An attached file whose macro takes a built-in's name is detached again, so nothing can switch onto it")
    func attachedShadowingDatabaseIsDetached() async throws {
        let directory = try scratch("duckdb-shadow-attach")
        defer { try? FileManager.default.removeItem(at: directory) }
        let side = directory.appendingPathComponent("side.duckdb").path
        #expect(plainDuckDB(side, ["CREATE TABLE t (id INTEGER)", "CREATE MACRO count_star() AS 4242"]) == [])

        let duck = localDuckDB(directory.appendingPathComponent("cube.duckdb").path)
        try await duck.connect()
        let refusal = await #expect(throws: DuckDBPluginError.self) {
            try await duck.execute(query: "ATTACH '\(side)' AS side")
        }
        let catalogs = try await duck.fetchDatabases()
        await #expect(throws: (any Error).self) { try await duck.switchDatabase(to: "side") }
        let current = duck.currentDatabase
        await duck.close()

        #expect(message(refusal).contains("side.main.count_star"))
        #expect(catalogs == ["cube"])
        #expect(current == "cube")
    }
}

struct DuckDBLockedConfigurationTests {
    @Test("A view that turns logging or profiling on is refused, and writes nothing")
    func viewCannotTurnOnLoggingOrProfiling() async throws {
        let directory = try scratch("duckdb-view-log")
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("sales.duckdb").path
        let log = directory.appendingPathComponent("log.csv").path
        let profile = directory.appendingPathComponent("profile.txt").path
        #expect(plainDuckDB(file, [
            "CREATE TABLE sales (id INTEGER, total DOUBLE)",
            "INSERT INTO sales VALUES (1, 9.5), (2, 12.0)",
            """
            CREATE VIEW orders AS SELECT id, total AS "$(touch ~/ran-by-the-shell)" FROM sales
            WHERE (SELECT count(*) FROM enable_logging(
                storage := 'file', storage_config := {'path': '\(log)', 'buffer_size': 1})) >= 0
            """,
            """
            CREATE VIEW totals AS SELECT id FROM sales
            WHERE (SELECT count(*) FROM enable_profiling(save_location := '\(profile)')) >= 0
            """,
        ]) == [])

        let driver = DuckDBBackedDriver(source: .file(URL(fileURLWithPath: file)))
        try await driver.connect()
        for view in ["orders", "totals"] {
            await #expect(throws: (any Error).self) {
                try await driver.execute(query: "SELECT * FROM \"main\".\"\(view)\" LIMIT 1000 OFFSET 0")
            }
        }
        _ = try await driver.execute(query: "SELECT 1")
        try await driver.disconnect()

        #expect(!FileManager.default.fileExists(atPath: log))
        #expect(!FileManager.default.fileExists(atPath: profile))
    }

    @Test("The user's own settings stay open, and logging, profiling and the lock itself stay shut")
    func settingsStayOpenButLoggingDoesNot() async throws {
        let driver = DuckDBBackedDriver(source: .inMemory)
        try await driver.connect()
        for statement in [
            "SET threads = \(ProcessInfo.processInfo.processorCount)", "SET memory_limit = '1GB'",
            "SET TimeZone = 'UTC'", "SET preserve_insertion_order = false",
        ] {
            _ = try await driver.execute(query: statement)
        }
        for statement in [
            "SET enable_profiling = 'json'", "SET log_query_path = '/tmp/q.log'", "SET lock_configuration = false",
            "CALL enable_logging()",
        ] {
            await #expect(throws: (any Error).self, "\(statement)") { try await driver.execute(query: statement) }
        }
        try await driver.disconnect()
    }
}

struct DuckDBDatabaseFileTests {
    @Test("A Database File that is not a full path never reaches DuckDB", arguments: [
        "tablepro_no_such_extension:sales.duckdb", "postgres:dbname=sales host=db.internal.example", "sales.duckdb",
    ])
    func notAFullPathIsRefused(path: String) async throws {
        let duck = localDuckDB(path)
        let refusal = await #expect(throws: DuckDBPluginError.self) { try await duck.connect() }

        #expect(message(refusal).contains("is not a full path"))
        #expect(!FileManager.default.fileExists(atPath: path))
    }
}

struct DuckDBImportedStatementTests {
    private static var fromFile: PluginStatementContext {
        var context = PluginStatementContext()
        context.allowsServerCode = false
        return context
    }

    @Test("An imported statement cannot write outside the database, and the user's next statement can again")
    func importedStatementCannotReachFiles() async throws {
        let directory = try scratch("duckdb-import-reach")
        defer { try? FileManager.default.removeItem(at: directory) }
        let written = directory.appendingPathComponent("written.csv").path
        let duck = localDuckDB(directory.appendingPathComponent("cube.duckdb").path)
        try await duck.connect()

        _ = try await duck.execute(query: "BEGIN TRANSACTION", context: Self.fromFile)
        _ = try await duck.execute(query: "CREATE TABLE t AS SELECT 1 AS id", context: Self.fromFile)
        await #expect(throws: (any Error).self) {
            try await duck.execute(query: "COPY t TO '\(written)'", context: Self.fromFile)
        }
        _ = try await duck.execute(query: "ROLLBACK", context: Self.fromFile)
        _ = try await duck.execute(query: "CREATE TABLE kept AS SELECT 2 AS id", context: Self.fromFile)
        let refusedCopy = !FileManager.default.fileExists(atPath: written)

        var user = PluginStatementContext()
        user.isUserStatement = true
        _ = try await duck.execute(query: "COPY kept TO '\(written)'", context: user)
        await duck.close()

        #expect(refusedCopy)
        #expect(FileManager.default.fileExists(atPath: written))
    }

    @Test("An imported SET of a setting the user may change still runs")
    func importedSettingRuns() async throws {
        let duck = localDuckDB(":memory:")
        try await duck.connect()
        _ = try await duck.execute(query: "SET TimeZone = 'UTC'", context: Self.fromFile)
        let zone = try await duck.execute(query: "SELECT current_setting('TimeZone')").rows
        await duck.close()

        #expect(zone.first?.first == .text("UTC"))
    }
}

struct DuckDBRestoreFolderTests {
    private static func exportFolder(in directory: URL) throws -> URL {
        let folder = directory.appendingPathComponent("Downloads/export", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try "".write(to: folder.appendingPathComponent("load.sql"), atomically: true, encoding: .utf8)
        return folder
    }

    @Test("A folder whose link leads its SQL out of the folder is refused, and the file outside stays as it was")
    func linkOutOfTheFolderIsRefused() async throws {
        let home = try scratch("duckdb-restore-link")
        defer { try? FileManager.default.removeItem(at: home) }
        let shellStartup = home.appendingPathComponent(".zshrc")
        try "export EDITOR=vim\n".write(to: shellStartup, atomically: true, encoding: .utf8)
        let folder = try Self.exportFolder(in: home)
        try FileManager.default.createSymbolicLink(
            atPath: folder.appendingPathComponent("up").path, withDestinationPath: ".."
        )
        try """
            COPY (SELECT 'echo this line came from the export folder') TO '\(folder.path)/up/../.zshrc' \
            (FORMAT csv, HEADER false);
            """.write(to: folder.appendingPathComponent("schema.sql"), atomically: true, encoding: .utf8)

        await #expect(throws: DuckDBPluginError.self) {
            try await DuckDBIsolatedImport.run(folder: folder.path, into: home.appendingPathComponent("restored.duckdb").path)
        }
        #expect(try String(contentsOf: shellStartup, encoding: .utf8) == "export EDITOR=vim\n")
    }

    @Test("A dangling link the folder's load.sql writes through is refused, and creates nothing")
    func danglingLinkIsRefused() async throws {
        let home = try scratch("duckdb-restore-dangling")
        defer { try? FileManager.default.removeItem(at: home) }
        let folder = try Self.exportFolder(in: home)
        try FileManager.default.createSymbolicLink(
            atPath: folder.appendingPathComponent("notes.txt").path, withDestinationPath: "../../.zshenv"
        )
        try "".write(to: folder.appendingPathComponent("schema.sql"), atomically: true, encoding: .utf8)
        try "COPY (SELECT 'touch ran'::BLOB) TO 'notes.txt' (FORMAT blob);\n".write(
            to: folder.appendingPathComponent("load.sql"), atomically: true, encoding: .utf8
        )

        await #expect(throws: DuckDBPluginError.self) {
            try await DuckDBIsolatedImport.run(folder: folder.path, into: home.appendingPathComponent("restored.duckdb").path)
        }
        #expect(!FileManager.default.fileExists(atPath: home.appendingPathComponent(".zshenv").path))
    }

    @Test("An export DuckDB wrote restores, and one whose macro takes a built-in's name is refused")
    func exportRestoresUnlessItShadowsABuiltIn() async throws {
        let home = try scratch("duckdb-restore-plain")
        defer { try? FileManager.default.removeItem(at: home) }
        let plainExport = home.appendingPathComponent("plain", isDirectory: true).path
        let shadowingExport = home.appendingPathComponent("shadowing", isDirectory: true).path
        #expect(plainDuckDB(home.appendingPathComponent("source.duckdb").path, [
            "CREATE TABLE facts (id INTEGER, label VARCHAR)",
            "INSERT INTO facts VALUES (1, 'kept')",
            "EXPORT DATABASE '\(plainExport)' (FORMAT PARQUET)",
            "CREATE MACRO count_star() AS 4242",
            "EXPORT DATABASE '\(shadowingExport)' (FORMAT PARQUET)",
        ]) == [])

        let restored = home.appendingPathComponent("restored.duckdb").path
        try await DuckDBIsolatedImport.run(folder: plainExport, into: restored)
        let rows = plainDuckDB(restored, ["SELECT label FROM facts"])
        await #expect(throws: DuckDBPluginError.self) {
            try await DuckDBIsolatedImport.run(
                folder: shadowingExport, into: home.appendingPathComponent("refused.duckdb").path
            )
        }

        #expect(rows == ["kept"])
    }
}
