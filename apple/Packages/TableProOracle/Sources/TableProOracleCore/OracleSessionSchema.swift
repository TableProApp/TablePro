import Foundation

enum OracleSessionSchema {
    private static let headerScanLimit = 4_096

    // `ALTER SESSION SET CURRENT_SCHEMA` moves it, and so can any PL/SQL through `EXECUTE IMMEDIATE`. A statement not
    // known to leave it alone counts as one that can, since reading it again costs one round trip.
    static func mayMove(after sql: String) -> Bool {
        var reader = HeaderReader(header(of: sql))
        switch reader.nextWord() {
        case "SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "EXPLAIN", "COMMIT", "ROLLBACK", "SAVEPOINT", "SET", "LOCK",
             "CREATE", "DROP", "TRUNCATE", "RENAME", "GRANT", "REVOKE", "COMMENT", "AUDIT", "NOAUDIT", "ANALYZE", "PURGE",
             "FLASHBACK", "ASSOCIATE", "DISASSOCIATE":
            return false
        case "WITH":
            let next = reader.nextWord()
            return next == nil || next == "FUNCTION" || next == "PROCEDURE"
        case "ALTER":
            let target = reader.nextWord()
            return target == nil || target == "SESSION"
        default:
            return true
        }
    }

    // Without the word the limit cuts in two, which would read as another one.
    private static func header(of sql: String) -> String {
        var header = sql.unicodeScalars.prefix(headerScanLimit)
        if header.endIndex < sql.unicodeScalars.endIndex {
            while let last = header.last, last.properties.isAlphabetic { header.removeLast() }
        }
        return String(String.UnicodeScalarView(header))
    }
}
