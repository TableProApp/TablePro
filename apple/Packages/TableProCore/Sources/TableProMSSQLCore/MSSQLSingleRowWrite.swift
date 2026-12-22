import Foundation

// A keyless UPDATE or DELETE that writes only when its match finds exactly one row. The rows are counted in the
// statement that writes them, over the same read, so a row stored after a lookup is either counted, and nothing is
// written, or not read at all. `TOP (1)` after a lookup run on its own could write that row in place of the one the
// user edited. No lock is taken beyond the write's own: `UPDLOCK, HOLDLOCK` on a heap held a table lock that blocked a
// concurrent insert until commit, measured on SQL Server 2022. A match that finds no row or two writes nothing, and the
// count the server reports, 0, refuses the save.
public enum MSSQLSingleRowWrite {
    private static let matchedAlias = "[matched]"

    // `assignments` and `match` are the statement's SET list and WHERE condition, each with its own placeholders, so
    // the parameters keep their order: the assignments' first, then the match's.
    public static func update(table: String, assignments: String, match: String, columns: [String]) -> String {
        let counted = countedMatch(table: table, match: match, columns: columns)
        return "UPDATE \(matchedAlias) SET \(assignments) FROM \(counted.source) WHERE \(counted.isOnlyRow)"
    }

    public static func delete(table: String, match: String, columns: [String]) -> String {
        let counted = countedMatch(table: table, match: match, columns: columns)
        return "DELETE \(matchedAlias) FROM \(counted.source) WHERE \(counted.isOnlyRow)"
    }

    // Every column stays readable through the derived table, since an expression a cell holds can name any of them.
    private static func countedMatch(
        table: String,
        match: String,
        columns: [String]
    ) -> (source: String, isOnlyRow: String) {
        let count = countColumn(for: columns)
        return (
            source: "(SELECT *, COUNT(*) OVER () AS \(count) FROM \(table) WHERE \(match)) AS \(matchedAlias)",
            isOnlyRow: "\(matchedAlias).\(count) = 1"
        )
    }

    // A derived table refuses two columns of one name, and SQL Server compares names by the database's collation, which
    // can ignore case, accents, width and characters it gives no weight, by rules no client can repeat. So the name
    // carries a digest of the table's column names: no column holds it unless one was named after this very table's
    // digest. The same columns give the same name, so the server reuses the statement's plan.
    static func countColumn(for columns: [String]) -> String {
        var digest: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in columns.joined(separator: "\u{0}").utf8 {
            digest = (digest ^ UInt64(byte)) &* 0x0000_0100_0000_01b3
        }
        let hex = String(digest, radix: 16)
        return "[tablepro_matches_\(String(repeating: "0", count: 16 - hex.count))\(hex)]"
    }
}
