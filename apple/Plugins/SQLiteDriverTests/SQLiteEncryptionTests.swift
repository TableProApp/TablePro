//
//  SQLiteEncryptionTests.swift
//  SQLiteDriverTests
//

import CSQLite
import Foundation
import TableProPluginKit
import TableProSQLiteCore
import Testing

struct SQLiteEncryptionTests {
    private static let rawKey = "x'2DD29CA851E7B56E4697B0E1F08507293D761A05CE4D1B628663F411A8086D99'"

    private let directory: URL

    init() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("sqlite-encryption-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    private func path(_ name: String) -> String {
        directory.appendingPathComponent(name).path
    }

    private func driver(
        _ name: String,
        key: String = "",
        attaching databases: [AttachedDatabase] = []
    ) -> SQLitePluginDriver {
        SQLitePluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: key, database: path(name),
            additionalFields: [AttachedDatabaseList.fieldId: AttachedDatabaseList.encode(databases)]
        ))
    }

    private func connect(
        _ name: String,
        key: String = "",
        attaching databases: [AttachedDatabase] = []
    ) async throws -> SQLitePluginDriver {
        let driver = driver(name, key: key, attaching: databases)
        try await driver.connect()
        return driver
    }

    private func makeDatabase(_ name: String, key: String = "") async throws {
        let driver = try await connect(name, key: key)
        _ = try await driver.execute(query: "CREATE TABLE notes (body TEXT)")
        _ = try await driver.execute(query: "INSERT INTO notes VALUES ('\(name)')")
        await driver.close()
    }

    // As another app linking that SQLCipher version would write it.
    private func makeDatabase(_ name: String, key: String, cipherVersion: Int) throws {
        var db: OpaquePointer?
        #expect(sqlite3_open(path(name), &db) == SQLITE_OK)
        defer { sqlite3_close(db) }
        for statement in [
            "PRAGMA key = '\(key)'",
            "PRAGMA cipher_compatibility = \(cipherVersion)",
            "CREATE TABLE notes (body TEXT)",
            "INSERT INTO notes VALUES ('\(name)')"
        ] {
            #expect(sqlite3_exec(db, statement, nil, nil, nil) == SQLITE_OK)
        }
    }

    private func body(_ driver: SQLitePluginDriver, _ table: String = "notes") async throws -> String? {
        try await driver.execute(query: "SELECT body FROM \(table)").rows.first?.first?.asText
    }

    private func failure(_ driver: SQLitePluginDriver) async -> SQLitePluginError? {
        do {
            try await driver.connect()
            await driver.close()
            return nil
        } catch {
            return error as? SQLitePluginError
        }
    }

    private func isPlain(_ name: String) throws -> Bool {
        try Data(contentsOf: URL(fileURLWithPath: path(name))).starts(with: Data("SQLite format 3\u{0}".utf8))
    }

    @Test("A file from every SQLCipher version opens with its key alone", arguments: [1, 2, 3, 4])
    func opensEveryVersion(version: Int) async throws {
        try makeDatabase("app.db", key: "secret", cipherVersion: version)
        let driver = try await connect("app.db", key: "secret")
        defer { driver.disconnect() }

        #expect(try await body(driver) == "app.db")
        _ = try await driver.execute(query: "UPDATE notes SET body = 'edited'")
        #expect(try await body(driver) == "edited")
    }

    @Test("A key keeps its quotes and spaces, and a raw key works", arguments: ["it's a \"key\" ", "mật khẩu", rawKey])
    func keepsTheKeyAsTyped(key: String) async throws {
        try await makeDatabase("app.db", key: key)
        #expect(try !isPlain("app.db"))
        let driver = try await connect("app.db", key: key)
        defer { driver.disconnect() }
        #expect(try await body(driver) == "app.db")
    }

    @Test("A missing key and a wrong one each say so, with the SQLSTATE that makes the app ask")
    func namesWhatIsWrong() async throws {
        try await makeDatabase("encrypted.db", key: "secret")

        let failures = [
            await failure(driver("encrypted.db")),
            await failure(driver("encrypted.db", key: "other"))
        ]
        let expected: [SQLitePluginError] = [.encryptedOrNotADatabase, .wrongEncryptionKey]
        #expect(failures.map { $0?.pluginErrorMessage } == expected.map(\.pluginErrorMessage))
        #expect(failures.allSatisfy { $0?.pluginSqlState == "28000" })
        #expect(failures.allSatisfy { $0?.errorDescription == $0?.pluginErrorMessage })
    }

    @Test("A file that is not encrypted opens with a leftover key, and the connection says the key is unused")
    func leftoverKeyDoesNotLockOut() async throws {
        try await makeDatabase("plain.db")
        let driver = try await connect("plain.db", key: "leftover")
        #expect(driver.connectionWarning != nil)
        _ = try await driver.execute(query: "UPDATE notes SET body = 'edited'")
        await driver.close()
        #expect(try isPlain("plain.db"))

        let again = try await connect("plain.db")
        #expect(again.connectionWarning == nil)
        #expect(try await body(again) == "edited")
        await again.close()
    }

    // The process that wrote these died, so the next open recovers them, whichever key and version it tries first.
    @Test("A leftover journal or WAL is recovered whole while the version is being found", arguments: [
        ("DELETE", 0), ("DELETE", 1), ("DELETE", 3), ("DELETE", 4), ("WAL", 0), ("WAL", 1), ("WAL", 3), ("WAL", 4)
    ])
    func recoversACrash(journal: String, cipherVersion: Int) async throws {
        var db: OpaquePointer?
        #expect(sqlite3_open(path("live.db"), &db) == SQLITE_OK)
        defer { sqlite3_close(db) }
        func run(_ statement: String) {
            #expect(sqlite3_exec(db, statement, nil, nil, nil) == SQLITE_OK, "\(statement)")
        }
        if cipherVersion > 0 {
            run("PRAGMA key = 'secret'")
            run("PRAGMA cipher_compatibility = \(cipherVersion)")
        }
        run("PRAGMA journal_mode = \(journal)")
        run("PRAGMA cache_size = 5")
        run("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)")
        run("""
            WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
            INSERT INTO notes SELECT i, printf('%0200d', i) FROM n
            """)
        // A small cache writes these to the file before the transaction ends.
        run("BEGIN")
        run("UPDATE notes SET body = 'unfinished' || body")
        for suffix in ["", "-journal", "-wal"] where FileManager.default.fileExists(atPath: path("live.db") + suffix) {
            try FileManager.default.copyItem(atPath: path("live.db") + suffix, toPath: path("crashed.db") + suffix)
        }
        #expect(FileManager.default.fileExists(atPath: path("crashed.db") + (journal == "WAL" ? "-wal" : "-journal")))
        run("ROLLBACK")

        let driver = try await connect("crashed.db", key: "secret")
        let sums = try await driver.execute(
            query: "SELECT count(*), sum(CAST(body AS INTEGER)) FROM notes WHERE body NOT LIKE 'unfinished%'"
        )
        #expect(sums.rows.first?.compactMap { $0.asText } == ["2000", "2001000"])
        #expect(try await driver.execute(query: "PRAGMA integrity_check").rows.first?.first?.asText == "ok")
        await driver.close()
    }

    @Test("Attached files open whether they share the key or are not encrypted")
    func attachesBothKinds() async throws {
        try await makeDatabase("app.db", key: "secret")
        try await makeDatabase("same.db", key: "secret")
        try await makeDatabase("plain.db")
        try await makeDatabase("other.db", key: "other")
        let driver = try await connect("app.db", key: "secret", attaching: [
            AttachedDatabase(name: "same", path: path("same.db")),
            AttachedDatabase(name: "plain", path: path("plain.db")),
            AttachedDatabase(name: "other", path: path("other.db"))
        ])
        defer { driver.disconnect() }

        #expect(try await body(driver, "same.notes") == "same.db")
        #expect(try await body(driver, "plain.notes") == "plain.db")
        #expect(try await driver.fetchSchemas() == ["same", "plain"])
        let warning = try #require(driver.connectionWarning)
        #expect(warning.contains("other"))
        #expect(!warning.contains("secret"))
    }

    @Test("Attached files open whichever SQLCipher version wrote each one", arguments: 1...4)
    func attachesEveryVersion(main: Int) async throws {
        try makeDatabase("app.db", key: "secret", cipherVersion: main)
        for version in 1...4 { try makeDatabase("v\(version).db", key: "secret", cipherVersion: version) }
        let driver = try await connect("app.db", key: "secret", attaching: (1...4).map {
            AttachedDatabase(name: "v\($0)", path: path("v\($0).db"))
        })
        defer { driver.disconnect() }
        #expect(driver.connectionWarning == nil)
        for version in 1...4 { #expect(try await body(driver, "v\(version).notes") == "v\(version).db") }
    }

    @Test("An attached file that another program holds, or that is no database, is named with its own reason")
    func attachFailuresKeepTheirReason() async throws {
        try await makeDatabase("app.db", key: "secret")
        try await makeDatabase("busy.db", key: "secret")
        try Data("not a database, only some text that is long enough".utf8).write(to: URL(fileURLWithPath: path("text.db")))
        var holder: OpaquePointer?
        #expect(sqlite3_open(path("busy.db"), &holder) == SQLITE_OK)
        defer { sqlite3_close(holder) }
        for statement in ["PRAGMA key = 'secret'", "BEGIN EXCLUSIVE"] {
            #expect(sqlite3_exec(holder, statement, nil, nil, nil) == SQLITE_OK)
        }

        let driver = try await connect("app.db", key: "secret", attaching: [
            AttachedDatabase(name: "busy", path: path("busy.db")),
            AttachedDatabase(name: "text", path: path("text.db"))
        ])
        defer { driver.disconnect() }
        let warning = try #require(driver.connectionWarning)
        #expect(warning.contains("database is locked"))
        #expect(warning.contains("does not open this file"))
        #expect(try await body(driver) == "app.db")
    }

    @Test("Work that needs another version waits for its turn, and gives up rather than wait for good")
    func versionsTakeTurns() throws {
        let versions = SQLiteCipherDefault(waitLimit: 0.05)
        try versions.holding(3) {
            #expect(defaultIterations() == "64000")
            try versions.holding(3) { #expect(defaultIterations() == "64000") }
            #expect(throws: SQLitePluginError.self) {
                try versions.holding(4) { Issue.record("Version 4 ran while version 3 was held") }
            }
        }
        #expect(defaultIterations() == "256000")
        let standard = try versions.holding(4) { defaultIterations() }
        #expect(standard == "256000")
    }

    // The version itself has no PRAGMA that reads it back; each one has its own count.
    private func defaultIterations() -> String? {
        var db: OpaquePointer?
        var statement: OpaquePointer?
        defer {
            sqlite3_finalize(statement)
            sqlite3_close(db)
        }
        guard sqlite3_open(":memory:", &db) == SQLITE_OK,
              sqlite3_prepare_v2(db, "PRAGMA cipher_default_kdf_iter", -1, &statement, nil) == SQLITE_OK,
              sqlite3_step(statement) == SQLITE_ROW else { return nil }
        return sqlite3_column_text(statement, 0).map { String(cString: $0) }
    }

    // With SQLCipher's own defaults, a file made from version 1 to 3 this way opens with no passphrase at all.
    @Test("A file made from an encrypted one opens with the same key", arguments: 1...4)
    func copiesKeepTheKey(version: Int) async throws {
        try makeDatabase("app.db", key: "secret", cipherVersion: version)
        let driver = try await connect("app.db", key: "secret")
        _ = try await driver.execute(query: "/* copy */ vacuum into '\(path("copy.db"))'")
        _ = try await driver.execute(query: "ATTACH '\(path("new.db"))' AS new")
        _ = try await driver.execute(query: "CREATE TABLE new.notes AS SELECT 1 AS id, 'new.db' AS body")
        await driver.close()

        for (name, expected) in [("copy.db", "app.db"), ("new.db", "new.db")] {
            #expect(try !isPlain(name))
            let copy = try await connect(name, key: "secret")
            #expect(try await body(copy) == expected)
            await copy.close()
        }
    }

    @Test("Temporary data stays on disk for a plain file and in memory for an encrypted one")
    func temporaryStorage() async throws {
        try await makeDatabase("plain.db")
        try await makeDatabase("encrypted.db", key: "secret")
        for (name, key, expected) in [("plain.db", "", "1"), ("encrypted.db", "secret", "0")] {
            let driver = try await connect(name, key: key)
            #expect(try await driver.execute(query: "PRAGMA temp_store").rows.first?.first?.asText == expected)
            await driver.close()
        }
    }

    @Test("The editor can decrypt into another file; a statement from outside or at Read-Only cannot")
    func exportOnlyForTheEditor() async throws {
        try await makeDatabase("app.db", key: "secret")
        let driver = try await connect("app.db", key: "secret")
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "ATTACH '\(path("out.db"))' AS out KEY ''")
        let export = "SELECT sqlcipher_export('out')"

        var write = PluginStatementContext()
        write.origin = .external
        write.hostSplit = true
        write.allowsServerCode = false
        var read = write
        read.readOnly = true
        for context in [write, read, PluginStatementContext(enforcesReadOnly: true)] {
            await #expect(throws: (any Error).self) {
                _ = try await driver.execute(query: export, context: context)
            }
        }
        #expect(try await driver.execute(query: "SELECT count(*) FROM out.sqlite_master").rows.first?.first?.asText == "0")

        _ = try await driver.execute(query: export, context: PluginStatementContext())
        #expect(try await body(driver, "out.notes") == "app.db")
    }

    @Test("A statement from outside cannot change the key", arguments: [
        "PRAGMA rekey = 'taken'", "PRAGMA KEY = 'taken'", "PRAGMA cipher_log = '/tmp/x'", "PRAGMA cipher_default_kdf_iter = 1"
    ])
    func keyIsTheUsersAlone(statement: String) async throws {
        try await makeDatabase("app.db", key: "secret")
        let driver = try await connect("app.db", key: "secret")
        var context = PluginStatementContext()
        context.origin = .external
        context.hostSplit = true
        context.allowsServerCode = false
        await #expect(throws: (any Error).self) {
            _ = try await driver.execute(query: statement, context: context)
        }
        await driver.close()
        let again = try await connect("app.db", key: "secret")
        #expect(try await body(again) == "app.db")
        await again.close()
    }
}
