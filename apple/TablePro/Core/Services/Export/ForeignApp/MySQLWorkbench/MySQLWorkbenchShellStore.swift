//
//  MySQLWorkbenchShellStore.swift
//  TablePro
//

import Foundation
import os
import SQLite3
import TableProImport
import TableProPluginKit

// Workbench 26 keeps its connections in MySQL Shell's backend database, and their passwords in MySQL Shell's own store.
enum MySQLWorkbenchShellStore {
    private static let logger = Logger(subsystem: "com.TablePro", category: "MySQLWorkbenchShellStore")

    // Every connection hangs from this folder, which Workbench names `/`.
    private static let rootFolder = 1
    private static let maximumFolderDepth = 16
    // Far above what the connection editor writes, so a crafted row is not held in memory.
    private static let maximumOptionsByteCount = 64 * 1_024

    private struct Folder {
        let parent: Int?
        let caption: String
    }

    static func connections(at url: URL) throws -> [MySQLWorkbenchConnection] {
        let unreadable = ForeignAppImportError.unreadableFile(url)
        var db: OpaquePointer?
        // Read-only, so no journal file appears in another app's data directory.
        let opened = sqlite3_open_v2(url.path, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX, nil)
        defer { sqlite3_close(db) }
        guard opened == SQLITE_OK,
              sqlite3_exec(db, "PRAGMA trusted_schema = OFF; BEGIN", nil, nil, nil) == SQLITE_OK,
              holdsPlainTables(db),
              let folders = folders(in: db) else { throw unreadable }

        var statement: OpaquePointer?
        let sql = """
            SELECT c.id, c.db_type, c.caption,
                   CASE WHEN length(CAST(c.options AS BLOB)) <= \(maximumOptionsByteCount) THEN c.options END,
                   p.folder_path_id
            FROM db_connection c JOIN profile_has_db_connection p ON p.db_connection_id = c.id
            ORDER BY p.profile_id, p.folder_path_id, p."index", c.id
            """
        guard sqlite3_prepare_v2(db, sql, -1, &statement, nil) == SQLITE_OK else { throw unreadable }
        defer { sqlite3_finalize(statement) }

        var connections: [MySQLWorkbenchConnection] = []
        var seen: Set<Int> = []
        var code = sqlite3_step(statement)
        while code == SQLITE_ROW {
            try Task.checkCancellation()
            let id = Int(sqlite3_column_int64(statement, 0))
            // Two profiles can hold one connection.
            if seen.insert(id).inserted {
                if let json = text(statement, 3),
                   let options = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] {
                    connections.append(connection(
                        id: id,
                        type: text(statement, 1) ?? "",
                        name: (text(statement, 2) ?? "").trimmingCharacters(in: .whitespacesAndNewlines),
                        options: Options(values: options),
                        groupPath: path(to: Int(sqlite3_column_int64(statement, 4)), in: folders)
                    ))
                } else {
                    logger.warning("Skipping a MySQL Workbench connection whose options could not be read")
                }
            }
            code = sqlite3_step(statement)
        }
        guard code == SQLITE_DONE else { throw unreadable }
        return connections
    }

    // MARK: - Folders

    // The file is another app's, so a view named like one of its tables is not run.
    private static func holdsPlainTables(_ db: OpaquePointer?) -> Bool {
        var statement: OpaquePointer?
        let sql = """
            SELECT count(*) FROM sqlite_master
            WHERE type = 'table' AND name IN ('db_connection', 'profile_has_db_connection', 'folder_path')
            """
        guard sqlite3_prepare_v2(db, sql, -1, &statement, nil) == SQLITE_OK else { return false }
        defer { sqlite3_finalize(statement) }
        return sqlite3_step(statement) == SQLITE_ROW && sqlite3_column_int(statement, 0) == 3
    }

    private static func folders(in db: OpaquePointer?) -> [Int: Folder]? {
        var statement: OpaquePointer?
        let sql = "SELECT id, parent_folder_id, caption FROM folder_path"
        guard sqlite3_prepare_v2(db, sql, -1, &statement, nil) == SQLITE_OK else { return nil }
        defer { sqlite3_finalize(statement) }

        var folders: [Int: Folder] = [:]
        var code = sqlite3_step(statement)
        while code == SQLITE_ROW {
            let hasParent = sqlite3_column_type(statement, 1) != SQLITE_NULL
            folders[Int(sqlite3_column_int64(statement, 0))] = Folder(
                parent: hasParent ? Int(sqlite3_column_int64(statement, 1)) : nil,
                caption: text(statement, 2) ?? ""
            )
            code = sqlite3_step(statement)
        }
        return code == SQLITE_DONE ? folders : nil
    }

    private static func path(to id: Int, in folders: [Int: Folder]) -> [String] {
        var path: [String] = []
        var next: Int? = id
        // The depth also ends a loop of folders that name each other.
        while let id = next, id != rootFolder, path.count < maximumFolderDepth, let folder = folders[id] {
            path.append(folder.caption)
            next = folder.parent
        }
        return path.reversed()
    }

    // MARK: - Connection

    // MySQL Shell's connection options, as the connection editor saves them.
    private struct Options {
        let values: [String: Any]

        func filled(_ key: String) -> String? {
            let raw = values[key] as? String ?? (values[key] as? NSNumber)?.stringValue
            let value = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return value.isEmpty ? nil : value
        }
    }

    private static func connection(
        id: Int,
        type: String,
        name: String,
        options: Options,
        groupPath: [String]
    ) -> MySQLWorkbenchConnection {
        let sourceId = "mysqlsh-\(id)"
        guard type.lowercased() != "sqlite" else {
            return MySQLWorkbenchConnection(
                sourceId: sourceId,
                settings: ExportableConnection(
                    name: name,
                    host: "",
                    port: 0,
                    database: options.filled("dbFile") ?? "",
                    username: "",
                    type: "SQLite"
                ),
                groupPath: groupPath
            )
        }
        let host = options.filled("host")
        // The editor clears one of the two, and MySQL Shell takes a socket only with no host or `localhost`.
        let isLocal = host.map { $0.lowercased() == MySQLWorkbenchConnection.defaultHost } ?? true
        let socket = isLocal ? options.filled("socket") : nil
        let ssh = options.filled("ssh").map { ssh($0, keyFile: options.filled("ssh-identity-file")) }

        var connection = MySQLWorkbenchConnection(
            sourceId: sourceId,
            settings: ExportableConnection(
                name: name,
                host: host ?? MySQLWorkbenchConnection.defaultHost,
                port: options.filled("port").flatMap { UInt16($0) }.map(Int.init) ?? MySQLWorkbenchConnection.defaultPort,
                database: options.filled("schema") ?? "",
                username: options.filled("user") ?? "",
                type: serverType(type, options: options),
                sshConfig: ssh,
                sslConfig: ssl(options),
                additionalFields: socket.map {
                    [MySQLWorkbenchConnection.socketPathField: ($0 as NSString).expandingTildeInPath]
                }
            ),
            groupPath: groupPath
        )
        if ssh != nil, let configFile = options.filled("ssh-config-file") {
            connection.notes.append(String(format: String(localized: "SSH config file not imported: %@"), configFile))
        }
        return connection
    }

    // A way in that TablePro lacks keeps its own name, so the review says why the row is unchecked.
    private static func serverType(_ type: String, options: Options) -> String {
        guard type.lowercased() == "mysql" else { return type.isEmpty ? "unknown" : type }
        if options.filled("bastion-id") != nil || options.filled("mysql-db-system-id") != nil {
            return "MySQL OCI Bastion"
        }
        return options.filled("scheme") == "mysqlx" ? "MySQL X Protocol" : "MySQL"
    }

    // `user@host[:port]`, where the user may hold an `@` of its own.
    private static func ssh(_ address: String, keyFile: String?) -> ExportableSSHConfig {
        let address = address.hasPrefix("ssh://") ? String(address.dropFirst("ssh://".count)) : address
        let at = address.lastIndex(of: "@")
        let (host, port) = MySQLWorkbenchConnection.splitPort(at.map { String(address[address.index(after: $0)...]) } ?? address)
        return MySQLWorkbenchConnection.ssh(
            host: host,
            port: port,
            username: at.map { String(address[..<$0]) } ?? "",
            keyFile: keyFile
        )
    }

    private static func ssl(_ options: Options) -> ExportableSSLConfig? {
        // MySQL Shell prefers TLS when the connection names no mode.
        let written = options.filled("ssl-mode") ?? SSLMode.preferred.rawValue
        guard PortableSSLMode(carrying: written) != .disabled else { return nil }
        return ExportableSSLConfig(
            mode: written,
            caCertificatePath: options.filled("ssl-ca"),
            clientCertificatePath: options.filled("ssl-cert"),
            clientKeyPath: options.filled("ssl-key")
        )
    }

    private static func text(_ statement: OpaquePointer?, _ index: Int32) -> String? {
        sqlite3_column_text(statement, index).map { String(cString: $0) }
    }
}
