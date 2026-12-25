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

    private static let defaultVersionLock = NSLock()

    // ATTACH and VACUUM INTO take a file's settings from a default the whole process shares, not from the open file:
    // a copy of a version 3 file would open with neither version's settings (measured on 4.22.0).
    static func withDefaultVersion<T>(_ version: Int, on db: OpaquePointer, _ body: () throws -> T) rethrows -> T {
        try defaultVersionLock.withLock {
            sqlite3_exec(db, "PRAGMA cipher_default_compatibility = \(version)", nil, nil, nil)
            defer { sqlite3_exec(db, "PRAGMA cipher_default_compatibility = \(compatibleVersions[0])", nil, nil, nil) }
            return try body()
        }
    }

    // The key is always named, and a file that is not encrypted attaches with an empty one.
    static func attach(_ path: String, as name: String, key: String, version: Int, on db: OpaquePointer) throws {
        let target = "ATTACH DATABASE \(SQLQuoting.stringLiteral(path)) AS \(SQLQuoting.stringLiteral(name)) KEY "
        for version in [version] + compatibleVersions.filter({ $0 != version }) {
            let result = withDefaultVersion(version, on: db) {
                sqlite3_exec(db, target + SQLQuoting.stringLiteral(key), nil, nil, nil)
            }
            if result == SQLITE_OK { return }
            guard result & 0xFF == SQLITE_NOTADB else {
                throw SQLitePluginError.queryFailed(String(cString: sqlite3_errmsg(db)))
            }
        }
        guard sqlite3_exec(db, target + "''", nil, nil, nil) == SQLITE_OK else {
            throw SQLitePluginError.wrongEncryptionKey
        }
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
