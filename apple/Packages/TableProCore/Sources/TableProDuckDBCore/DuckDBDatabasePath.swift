import Foundation

// DuckDB reads `name:rest` as "load extension `name`, installing it if it is known, and attach `rest` through it", so
// `postgres:host=...` opens libpq at that host and `https://...` fetches the database. No extension name or URL scheme
// starts with `/`. An empty path is the in-memory database, as is `:memory:`; `:memory:x` is a file of that name.
public enum DuckDBDatabasePath {
    public static func isFullPathOrInMemory(_ path: String) -> Bool {
        path.isEmpty || path == ":memory:" || path.hasPrefix("/")
    }
}
