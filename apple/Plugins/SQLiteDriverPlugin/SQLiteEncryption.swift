//
//  SQLiteEncryption.swift
//  TablePro
//

#if os(iOS)
import SQLite3
#else
import CSQLite
#endif
import Foundation
import TableProSQLiteCore
import TableProSQLQuoting

// Opens a file with or without a SQLCipher key. A key is never refused when it is set: a wrong one, a missing one and
// one from another SQLCipher version all give the same SQLITE_NOTADB, at the first read.
nonisolated enum SQLiteEncryption {
    // SQLCipher changed its default settings in each of these versions, and a file does not say which one wrote it.
    // The newest comes first, so a new file gets its settings.
    private static let compatibleVersions = [4, 3, 2, 1]
    private static let lockWaitMilliseconds: Int32 = 5_000

    // `version` is nil for a file that opens without the key it was given: the caller says so, and opens it.
    static func open(
        key: String,
        handle: () throws -> OpaquePointer
    ) throws -> (db: OpaquePointer, version: Int?) {
        let unencrypted = try handle()
        if !key.isEmpty { sqlite3_busy_timeout(unencrypted, lockWaitMilliseconds) }
        let found = firstRead(unencrypted)
        // Without a key, any other failure, such as a lock another process holds, is left for the first statement to
        // report. With one, only a file that was read counts as unencrypted.
        if key.isEmpty ? found != SQLITE_NOTADB : found == SQLITE_OK && !isEmpty(unencrypted) {
            SQLiteTemporaryStorage.keepOnDisk(unencrypted)
            return (unencrypted, nil)
        }
        sqlite3_close(unencrypted)
        guard !key.isEmpty else { throw SQLitePluginError.encryptedOrNotADatabase }

        for version in compatibleVersions {
            let db = try handle()
            sqlite3_busy_timeout(db, lockWaitMilliseconds)
            sqlite3_exec(db, "PRAGMA key = \(SQLQuoting.stringLiteral(key))", nil, nil, nil)
            // ATTACH without a KEY passes on this file's key. Unless it is kept as typed, that is the derived one, and a
            // file made from version 1 to 3 then opens with no passphrase at all (measured on 4.22.0).
            sqlite3_exec(db, "PRAGMA cipher_store_pass = 1", nil, nil, nil)
            sqlite3_exec(db, "PRAGMA cipher_compatibility = \(version)", nil, nil, nil)
            switch firstRead(db) {
            case SQLITE_OK:
                return (db, version)
            case SQLITE_NOTADB:
                sqlite3_close(db)
            default:
                let message = String(cString: sqlite3_errmsg(db))
                sqlite3_close(db)
                throw SQLitePluginError.connectionFailed(message)
            }
        }
        throw SQLitePluginError.wrongEncryptionKey
    }

    // The key is always named, and a file that is not encrypted attaches with an empty one. A lock another program holds
    // on the file ends the wait here: nothing can stop this one, and the connection waits for it.
    static func attach(_ path: String, as name: String, key: String, version: Int, on db: OpaquePointer) throws {
        sqlite3_busy_timeout(db, lockWaitMilliseconds)
        let target = "ATTACH DATABASE \(SQLQuoting.stringLiteral(path)) AS \(SQLQuoting.stringLiteral(name)) KEY "
        for version in [version] + compatibleVersions.filter({ $0 != version }) {
            let result = try SQLiteCipherDefault.shared.holding(version) {
                sqlite3_exec(db, target + SQLQuoting.stringLiteral(key), nil, nil, nil)
            }
            if result == SQLITE_OK { return }
            guard result & 0xFF == SQLITE_NOTADB else {
                throw SQLitePluginError.queryFailed(String(cString: sqlite3_errmsg(db)))
            }
        }
        let unencrypted = sqlite3_exec(db, target + "''", nil, nil, nil)
        if unencrypted == SQLITE_OK { return }
        throw unencrypted & 0xFF == SQLITE_NOTADB
            ? SQLitePluginError.wrongEncryptionKey
            : SQLitePluginError.queryFailed(String(cString: sqlite3_errmsg(db)))
    }

    // A file with no pages yet takes the key it is given.
    private static func isEmpty(_ db: OpaquePointer) -> Bool {
        var statement: OpaquePointer?
        defer { sqlite3_finalize(statement) }
        guard sqlite3_prepare_v2(db, "PRAGMA page_count", -1, &statement, nil) == SQLITE_OK,
              sqlite3_step(statement) == SQLITE_ROW else { return false }
        return sqlite3_column_int64(statement, 0) == 0
    }

    // Reads the first page through the handle itself. Opening the file a second time to look at its header would drop
    // the locks this process holds on it.
    private static func firstRead(_ db: OpaquePointer) -> Int32 {
        let result = sqlite3_exec(db, "PRAGMA schema_version", nil, nil, nil)
        return result & 0xFF
    }
}

// ATTACH and VACUUM INTO take a file's settings from a default the whole process shares, not from the open file: a copy
// of a version 3 file would open with neither version's settings (measured on 4.22.0). Work that needs the same version
// runs together, and a wait for another version ends in an error, since a copy can take minutes and a Stop cannot reach
// the wait.
nonisolated final class SQLiteCipherDefault: @unchecked Sendable {
    static let shared = SQLiteCipherDefault()

    private static let standardVersion = 4
    private let waitLimit: TimeInterval
    private let condition = NSCondition()
    private var version = SQLiteCipherDefault.standardVersion
    private var holders = 0

    init(waitLimit: TimeInterval = 5) {
        self.waitLimit = waitLimit
    }

    func holding<T>(_ wanted: Int, _ body: () throws -> T) throws -> T {
        try take(wanted)
        defer { release() }
        return try body()
    }

    private func take(_ wanted: Int) throws {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date(timeIntervalSinceNow: waitLimit)
        while holders > 0, version != wanted {
            guard condition.wait(until: deadline) else {
                throw SQLitePluginError.queryFailed(
                    String(localized: "Another encrypted file is being copied. Try again when that finishes.")
                )
            }
        }
        apply(wanted)
        holders += 1
    }

    private func release() {
        condition.lock()
        defer { condition.unlock() }
        holders -= 1
        guard holders == 0 else { return }
        apply(Self.standardVersion)
        condition.broadcast()
    }

    // Through a handle of its own: a statement's authorizer can refuse the PRAGMA on the connection that runs it.
    private func apply(_ wanted: Int) {
        guard version != wanted else { return }
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        guard sqlite3_open(":memory:", &db) == SQLITE_OK else { return }
        sqlite3_exec(db, "PRAGMA cipher_default_compatibility = \(wanted)", nil, nil, nil)
        version = wanted
    }
}
