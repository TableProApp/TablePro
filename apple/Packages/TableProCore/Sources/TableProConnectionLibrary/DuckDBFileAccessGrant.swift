import Foundation

// A DuckDB connection reaches files outside its database only when `duckdbAllowFileAccess` is "true", so a connection
// from a file, a link or another person starts without. Connections saved before the field existed keep the access
// they had, once, on the device that holds them.
public enum DuckDBFileAccessGrant {
    public static let fieldId = "duckdbAllowFileAccess"
    public static let grantedKey = "com.TablePro.duckdbFileAccessGranted"

    public static func grantingSaved(typeId: String, fields: [String: String]) -> [String: String] {
        guard typeId == "DuckDB", fields[fieldId] == nil else { return fields }
        var granted = fields
        granted[fieldId] = "true"
        return granted
    }
}
