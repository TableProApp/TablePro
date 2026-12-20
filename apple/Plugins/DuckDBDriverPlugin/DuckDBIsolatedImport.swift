//
//  DuckDBIsolatedImport.swift
//  DuckDBDriverPlugin
//

import CDuckDB
import Foundation
import TableProDuckDBCore

// DuckDB's settings for running untrusted SQL ("Securing DuckDB" in its operations manual), on an instance of its own,
// since `enable_external_access` cannot be turned back on once a session turns it off.
nonisolated enum DuckDBIsolatedImport {
    static let openOptions: [(name: String, value: String)] = [
        ("autoinstall_known_extensions", "false"),
        ("autoload_known_extensions", "false"),
        ("allow_community_extensions", "false"),
        (DuckDBExpressionDepth.configurationOption, DuckDBExpressionDepth.limit),
    ] + DuckDBTaskThreads.openOptions

    // duckdb_set_config rejects allowed_directories, and DuckDB refuses to change it once external access is off.
    static func lockdownStatements(allowing folder: String) -> [String] {
        [
            "SET allowed_directories = system.main.list_value(\(DuckDBSchemaQueries.quoteLiteral(folder)))",
            "SET enable_external_access = false",
            "SET lock_configuration = true",
        ]
    }

    static func importStatement(folder: String) -> String {
        "IMPORT DATABASE \(DuckDBSchemaQueries.quoteLiteral(folder))"
    }

    // DuckDB checks a path against allowed_directories after collapsing `..` as text and, for a link that points
    // nowhere yet, by the link's own name, so a link in the folder lets its SQL write outside it. The import reads a
    // private copy that holds no link, which a folder changed while the restore runs cannot reach either.
    static func run(folder: String, into file: String) async throws {
        let copy = try FileManager.default.url(
            for: .itemReplacementDirectory, in: .userDomainMask,
            appropriateFor: URL(fileURLWithPath: file).deletingLastPathComponent(), create: true
        )
        defer { try? FileManager.default.removeItem(at: copy) }
        let privateFolder = copy.appendingPathComponent("export", isDirectory: true)
        try copyWithoutLinks(from: folder, to: privateFolder.path)
        try requireNoLinks(in: privateFolder.path)
        let live = DuckDBLiveConnectionBox()
        try await withTaskCancellationHandler {
            try importFolder(privateFolder.path, into: file, live: live)
        } onCancel: {
            live.interrupt()
        }
    }

    static func copyWithoutLinks(from source: String, to destination: String) throws {
        let files = FileManager.default
        try files.createDirectory(atPath: destination, withIntermediateDirectories: false)
        var pending = [(source: source, destination: destination)]
        while let next = pending.popLast() {
            for name in try files.contentsOfDirectory(atPath: next.source) {
                let from = (next.source as NSString).appendingPathComponent(name)
                let to = (next.destination as NSString).appendingPathComponent(name)
                switch try files.attributesOfItem(atPath: from)[.type] as? FileAttributeType {
                case .typeDirectory?:
                    try files.createDirectory(atPath: to, withIntermediateDirectories: false)
                    pending.append((source: from, destination: to))
                case .typeRegular?:
                    try files.copyItem(atPath: from, toPath: to)
                default:
                    throw refusal(for: String(from.dropFirst(source.count + 1)))
                }
            }
        }
    }

    // A file swapped for a link between the check and the copy arrives as a link, so the copy is walked again.
    static func requireNoLinks(in folder: String) throws {
        let files = FileManager.default
        var pending = [folder]
        while let directory = pending.popLast() {
            for name in try files.contentsOfDirectory(atPath: directory) {
                let path = (directory as NSString).appendingPathComponent(name)
                switch try files.attributesOfItem(atPath: path)[.type] as? FileAttributeType {
                case .typeDirectory?: pending.append(path)
                case .typeRegular?: break
                default: throw refusal(for: String(path.dropFirst(folder.count + 1)))
                }
            }
        }
    }

    private static func refusal(for entry: String) -> DuckDBPluginError {
        .queryFailed(String(
            format: String(localized: "The folder holds %@, which is not a regular file or folder. A DuckDB export holds only those."),
            entry
        ))
    }

    private static func importFolder(_ folder: String, into file: String, live: DuckDBLiveConnectionBox) throws {
        DuckDBExtensionPolicy.registerLinkedExtensions()
        var config: duckdb_config?
        guard duckdb_create_config(&config) != DuckDBError else {
            throw DuckDBPluginError.connectionFailed("DuckDB could not allocate a configuration")
        }
        defer { duckdb_destroy_config(&config) }
        for option in openOptions where duckdb_set_config(config, option.name, option.value) == DuckDBError {
            throw DuckDBPluginError.connectionFailed("DuckDB rejected \(option.name) = \(option.value)")
        }

        let opened = DuckDBExpressionDepth.open(file, config: config)
        var database = opened.database
        guard opened.state != DuckDBError else {
            let detail = opened.error.map { String(cString: $0) } ?? "unknown error"
            duckdb_free(opened.error)
            throw DuckDBPluginError.connectionFailed("Failed to open DuckDB database at '\(file)': \(detail)")
        }
        defer { DuckDBExpressionDepth.close(&database) }
        let taskThreads = database.map { DuckDBTaskThreads(database: $0) }
        defer { taskThreads?.close() }

        var handle: duckdb_connection?
        guard duckdb_connect(database, &handle) != DuckDBError, let connection = handle else {
            throw DuckDBPluginError.connectionFailed("Failed to create DuckDB connection")
        }
        live.set(connection)
        defer {
            live.set(nil)
            duckdb_disconnect(&handle)
        }
        if Task.isCancelled { throw CancellationError() }

        // IMPORT DATABASE expands into the folder's statements, which duckdb_prepare refuses. An ATTACH among them
        // reads that file's expressions too.
        nonisolated(unsafe) let importing = connection
        let statements = lockdownStatements(allowing: folder) + [importStatement(folder: folder)]
        let outcome = DuckDBExpressionDepth.onStack { () -> (failure: String?, shadowing: [[String?]]) in
            for statement in statements {
                var result = duckdb_result()
                defer { duckdb_destroy_result(&result) }
                guard duckdb_query(importing, statement, &result) != DuckDBError else {
                    return (duckdb_result_error(&result).map { String(cString: $0) } ?? "Unknown DuckDB error", [])
                }
            }
            switch textRows(DuckDBBuiltInShadowing.query(), on: importing) {
            case .success(let rows): return (nil, rows)
            case .failure(let message): return (message.text, [])
            }
        } ?? (failure: "DuckDB did not run the import", shadowing: [])
        if let failure = outcome.failure {
            throw DuckDBPluginError.queryFailed(failure)
        }
        // The session copies what the folder built into the user's database, where such a macro would answer for the
        // built-in in every query TablePro sends.
        let shadowing = DuckDBBuiltInShadowing.names(fromRows: outcome.shadowing)
        guard shadowing.isEmpty else { throw DuckDBPluginError.shadowsBuiltIns(shadowing) }
    }

    private struct QueryFailure: Error {
        let text: String
    }

    private static func textRows(_ sql: String, on connection: duckdb_connection) -> Result<[[String?]], QueryFailure> {
        var result = duckdb_result()
        defer { duckdb_destroy_result(&result) }
        guard duckdb_query(connection, sql, &result) != DuckDBError else {
            return .failure(QueryFailure(text: duckdb_result_error(&result).map { String(cString: $0) } ?? sql))
        }
        let columns = duckdb_column_count(&result)
        return .success((0..<duckdb_row_count(&result)).map { row in
            (0..<columns).map { column in
                guard let cell = duckdb_value_varchar(&result, column, row) else { return nil }
                defer { duckdb_free(cell) }
                return String(cString: cell)
            }
        })
    }
}
