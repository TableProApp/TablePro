import Foundation

// Measured on DuckDB 1.5.4: `USE`, `SET schema`, `SET search_path`, `PRAGMA schema` and `RESET schema`, `RESET
// search_path` or `RESET ALL` each move where unqualified names resolve, and a ROLLBACK does not move it back. Dropping
// the schema or detaching the catalog the session is on moves it to `main`. A word inside a literal or a comment
// counts too: reading the position again costs one local query.
public enum DuckDBPositionMove {
    private static let movingWords: Set<String> = ["DETACH", "DROP", "PRAGMA", "RESET", "SET", "USE"]
    private static let longestWord = movingWords.map(\.utf16.count).max() ?? 0

    public static func mayMove(after query: String) -> Bool {
        let units = query as NSString
        var start = 0
        var index = 0
        while index <= units.length {
            if index < units.length, isWordUnit(units.character(at: index)) {
                index += 1
                continue
            }
            let length = index - start
            if length >= 3, length <= longestWord,
               movingWords.contains(units.substring(with: NSRange(location: start, length: length)).uppercased()) {
                return true
            }
            index += 1
            start = index
        }
        return false
    }

    // A digit or `$` continues a DuckDB name, so `SET1` is no `SET`. Any other unit ends the word: DuckDB reads some
    // non-ASCII spaces as spaces, and a name split there only costs a read.
    private static func isWordUnit(_ unit: UInt16) -> Bool {
        (0x41...0x5A).contains(unit) || (0x61...0x7A).contains(unit) || (0x30...0x39).contains(unit)
            || unit == 0x5F || unit == 0x24
    }
}
