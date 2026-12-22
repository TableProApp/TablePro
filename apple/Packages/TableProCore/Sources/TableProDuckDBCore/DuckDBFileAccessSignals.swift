import Foundation

// DuckDB's PermissionException for a path outside the allowed lists. The driver keeps DuckDB's text as the error's
// detail, and the host reads the refusal from it, since a release line's PluginKit carries no field for it.
public enum DuckDBFileAccessRefusal {
    public static let text = "file system operations are disabled by configuration"

    public static func matches(_ message: String?) -> Bool {
        message?.contains(text) ?? false
    }
}

// The files a host-run backup or restore picked, which a confined DuckDB session reaches for its statements. Sent as a
// session context, the one string channel a release line's PluginKit offers from the host alone: DuckDB lists no
// session context, so no menu or outside client can name this one.
public enum DuckDBHostChosenPaths {
    public static let sessionContextId = "tablepro.duckdb.hostChosenPaths"

    public static func value(for paths: [String]) -> String {
        guard let data = try? JSONEncoder().encode(paths) else { return "[]" }
        return String(bytes: data, encoding: .utf8) ?? "[]"
    }

    public static func paths(in value: String) -> [String]? {
        try? JSONDecoder().decode([String].self, from: Data(value.utf8))
    }
}
