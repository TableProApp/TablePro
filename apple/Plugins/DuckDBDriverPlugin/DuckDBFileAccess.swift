//
//  DuckDBFileAccess.swift
//  DuckDBDriverPlugin
//

import Foundation

// A view, macro, default or trigger in a file the user opens runs as its author wrote it, so SQL on a local database
// reaches no other file unless the connection allows it ("Securing DuckDB" in DuckDB's operations manual).
nonisolated enum DuckDBFileAccess {
    static let fieldId = "duckdbAllowFileAccess"

    static func isAllowed(fields: [String: String]) -> Bool {
        fields[fieldId] == "true"
    }

    // DuckDB keeps a database's WAL, its recovery and checkpoint copies, and its spill folder beside it.
    static func databaseFiles(_ path: String) -> [String] {
        [path, path + ".wal", path + ".wal.recovery", path + ".wal.checkpoint"]
    }

    static func spillFolder(_ path: String) -> String {
        path + ".tmp/"
    }

    // An existing folder opens as a folder; anything else as a database file, which a backup creates.
    static func allowances(for paths: [String], isFolder: (String) -> Bool) -> (files: [String], folders: [String]) {
        var files: [String] = []
        var folders: [String] = []
        for path in paths {
            if isFolder(path) {
                folders.append(path.hasSuffix("/") ? path : path + "/")
            } else {
                files += databaseFiles(path)
                folders.append(spillFolder(path))
            }
        }
        return (files, folders)
    }

    // Before external access goes off: DuckDB fixes both lists once it is off, and adds the open database itself.
    static func statements(files: [String], folders: [String]) -> [String] {
        var statements: [String] = []
        if !files.isEmpty {
            statements.append("SET allowed_paths = system.main.list_value(\(literals(files)))")
        }
        if !folders.isEmpty {
            statements.append("SET allowed_directories = system.main.list_value(\(literals(folders)))")
        }
        return statements + ["SET enable_external_access = false"]
    }

    private static func literals(_ values: [String]) -> String {
        values.map { DuckDBSchemaQueries.quoteLiteral($0) }.joined(separator: ", ")
    }

    // DuckDB's PermissionException for a path outside the allowed lists.
    static let refusalText = "file system operations are disabled by configuration"

    static func isRefusal(_ message: String) -> Bool {
        message.contains(refusalText)
    }

    static func refusedPath(in message: String) -> String? {
        guard let start = message.range(of: "Cannot access file \""),
              let end = message[start.upperBound...].range(of: "\" - ")
        else { return nil }
        return String(message[start.upperBound..<end.lowerBound])
    }
}
