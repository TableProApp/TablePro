//
//  DuckDBPositionParser.swift
//  DuckDBDriverPlugin
//
//  Reads the catalog and schema a connection is sitting on out of DuckDB's own settings.
//  Extracted so it can be tested without a database handle.
//

import Foundation

nonisolated enum DuckDBPositionParser {
    struct Position: Equatable {
        let catalog: String?
        let schema: String?
    }

    // `USE` writes where it landed into `search_path` as `catalog.schema`, readable without the `core_functions`
    // extension `current_database()` needs. The catalog keeps the caller's spelling, so it is matched against
    // `duckdb_databases()` before anything filters on it. A name holding `.`, `,` or `"` comes back in double quotes:
    // only a separator outside quotes splits, and the names come back unquoted.
    static func parse(settings: [String: String]) -> Position {
        let searchPath = settings["search_path"] ?? ""
        // DuckDB writes no space between entries, and a space it reports belongs to a name: `USE " other"` reads
        // ` other.main`.
        let firstEntry = String(searchPath[..<(firstUnquoted(",", in: searchPath) ?? searchPath.endIndex)])

        guard let separator = firstUnquoted(".", in: firstEntry) else {
            return Position(catalog: nil, schema: settings["schema"]?.nilIfEmptyPosition)
        }

        let catalog = unquoted(firstEntry[firstEntry.startIndex..<separator])
        let schema = unquoted(firstEntry[firstEntry.index(after: separator)...])
        return Position(
            catalog: catalog.nilIfEmptyPosition,
            schema: schema.nilIfEmptyPosition ?? settings["schema"]?.nilIfEmptyPosition
        )
    }

    private static func firstUnquoted(_ separator: Character, in text: String) -> String.Index? {
        var quoted = false
        for index in text.indices {
            if text[index] == "\"" {
                quoted.toggle()
            } else if text[index] == separator, !quoted {
                return index
            }
        }
        return nil
    }

    private static func unquoted(_ name: Substring) -> String {
        guard name.count > 1, name.first == "\"", name.last == "\"" else { return String(name) }
        return name.dropFirst().dropLast().replacingOccurrences(of: "\"\"", with: "\"", options: .literal)
    }
}

nonisolated private extension String {
    var nilIfEmptyPosition: String? { isEmpty ? nil : self }
}
