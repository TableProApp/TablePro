import Foundation
import TableProSQLQuoting

// A view, macro, default or trigger in a file runs as SQL the file's author wrote. It cannot run SET, so it changes a
// setting only through the table functions that check these names against the lock: enable_logging() and
// enable_profiling() write their output to a path the caller picks. Every other setting stays open to the user's own
// SET, since stored SQL has no way to reach it.
public enum DuckDBConfigurationLock {
    public static let settingNamesQuery = "SELECT name FROM system.main.duckdb_settings()"

    public static let lockedSettings: Set<String> = [
        "enable_logging", "enabled_log_types", "disabled_log_types", "logging_level", "logging_mode", "logging_sink",
        "logging_storage", "log_query_path",
        "enable_profiling", "profiling_coverage", "profiling_output", "profile_output", "profiling_mode",
        "tracked_metrics", "profiling_renderer_settings",
        "active_grammar_extensions", "allow_extension_repositories",
        // DuckDB refuses these two in the list.
        "allowed_configs", "lock_configuration",
    ]

    // A `[...]` literal would bind a bare list_value.
    public static func statements(settingNames: [String]) -> [String] {
        let allowed = settingNames
            .filter { !lockedSettings.contains($0.lowercased()) }
            .map { SQLQuoting.stringLiteral($0) }
        return [
            "SET allowed_configs = system.main.list_value(\(allowed.joined(separator: ", ")))",
            "SET lock_configuration = true",
        ]
    }
}

// DuckDB looks a bare function, an operator (`+`, `LIKE` as `~~`, `COUNT(*)` as `count_star`) and the calls inside its
// own macros up in the current catalog before system.main, so a macro stored under a built-in's name runs in its
// place wherever TablePro's SQL spells it. `NOT`, `IN` over a subquery and the column reads here bind no function.
public enum DuckDBBuiltInShadowing {
    public static func query(catalog: String? = nil) -> String {
        let scope = catalog.map { " AND f.database_name = \(SQLQuoting.stringLiteral($0))" } ?? ""
        return """
            SELECT DISTINCT f.database_name, f.schema_name, f.function_name
            FROM system.main.duckdb_functions() AS f
            WHERE NOT f.internal\(scope)
              AND system.main.lower(f.function_name) IN (
                  SELECT system.main.lower(b.function_name)
                  FROM system.main.duckdb_functions() AS b
                  WHERE b.internal
              )
            ORDER BY ALL
            """
    }

    public static func names(fromRows rows: [[String?]]) -> [String] {
        rows.compactMap { row in
            let parts = row.prefix(3).compactMap { $0 }
            return parts.count == 3 ? parts.joined(separator: ".") : nil
        }
    }
}
