//
//  ParquetTableFiles.swift
//  ParquetExportPlugin
//

import Foundation
import TableProPluginKit

public enum ParquetTableFiles {
    public static func write(
        _ tables: [PluginExportTable],
        destination: URL,
        progress: PluginExportProgress,
        writeTable: (PluginExportTable, URL) async throws -> Void
    ) async throws {
        for (index, entry) in zip(tables, files(for: tables, destination: destination)).enumerated() {
            try progress.checkCancellation()
            progress.setCurrentTable(entry.0.qualifiedName, index: index + 1)
            try await writeTable(entry.0, entry.1)
        }
    }

    // Two schemas can hold a table of one name, and a volume that ignores case holds `Users` and `users` as one file.
    static func files(for tables: [PluginExportTable], destination: URL) -> [URL] {
        guard tables.count > 1 else { return tables.map { _ in destination } }
        func url(_ name: String) -> URL { ParquetFileNaming.perTableURL(destination: destination, table: name) }
        func key(_ name: String) -> String { url(name).lastPathComponent.lowercased() }
        let sharing = Dictionary(grouping: tables) { key($0.name) }
        var used: Set<String> = []
        return tables.map { table in
            let base = sharing[key(table.name)]?.count == 1 ? table.name : table.qualifiedName
            var name = base
            var ordinal = 2
            while !used.insert(key(name)).inserted {
                name = "\(base) \(ordinal)"
                ordinal += 1
            }
            return url(name)
        }
    }
}
