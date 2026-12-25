import Foundation
import TableProSQLQuoting

// Measured on DuckDB 2.0.0: `USE` sets `search_path` to the one entry it lands on, and `SET search_path` takes back the
// value `duckdb_settings()` reports, quotes and spaces included. A dropped schema stays in the reported path, and
// setting that value again fails with nothing changed.
public enum DuckDBSearchPath {
    // A comma inside double quotes belongs to a name.
    public static func holdsSeveralEntries(_ value: String) -> Bool {
        var quoted = false
        for character in value {
            if character == "\"" {
                quoted.toggle()
            } else if character == ",", !quoted {
                return true
            }
        }
        return false
    }

    // What puts the path back after a `USE` of its first entry. Nil for a path the `USE` alone restores.
    public static func restoreStatement(_ value: String?) -> String? {
        guard let value, holdsSeveralEntries(value) else { return nil }
        return "SET search_path = \(SQLQuoting.stringLiteral(value))"
    }
}
