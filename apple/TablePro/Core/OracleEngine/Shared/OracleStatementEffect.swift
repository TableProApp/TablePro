import Foundation

// What a statement can leave behind in the session it ran on, by its first word. A block or a call can do anything.
nonisolated struct OracleStatementEffect: OptionSet, Sendable {
    let rawValue: Int

    static let writesRows = OracleStatementEffect(rawValue: 1 << 0)
    static let movesContainer = OracleStatementEffect(rawValue: 1 << 1)

    private static let writes: Set<String> = ["INSERT", "UPDATE", "DELETE", "MERGE"]
    private static let others: Set<String> = [
        "SELECT", "WITH", "EXPLAIN", "ALTER", "CREATE", "DROP", "TRUNCATE", "RENAME", "COMMENT", "GRANT", "REVOKE",
        "ANALYZE", "AUDIT", "NOAUDIT", "PURGE", "FLASHBACK", "LOCK", "SET", "COMMIT", "ROLLBACK", "SAVEPOINT",
    ]

    static func of(_ sql: String) -> OracleStatementEffect {
        let word = firstWord(of: sql)
        var effect: OracleStatementEffect = []
        if writes.contains(word) {
            effect.insert(.writesRows)
        } else if !others.contains(word) {
            effect.formUnion([.writesRows, .movesContainer])
        }
        if sql.range(of: "container", options: .caseInsensitive) != nil { effect.insert(.movesContainer) }
        return effect
    }

    private static func firstWord(of sql: String) -> String {
        var rest = Substring(sql)
        while let first = rest.unicodeScalars.first {
            if CharacterSet.whitespacesAndNewlines.contains(first) || first == "(" {
                rest = Substring(rest.unicodeScalars.dropFirst())
            } else if rest.hasPrefix("--") {
                guard let end = rest.firstIndex(where: \.isNewline) else { return "" }
                rest = rest[end...]
            } else if rest.hasPrefix("/*") {
                guard let end = rest.range(of: "*/") else { return "" }
                rest = rest[end.upperBound...]
            } else {
                break
            }
        }
        return rest.prefix { $0.isLetter }.uppercased()
    }
}
