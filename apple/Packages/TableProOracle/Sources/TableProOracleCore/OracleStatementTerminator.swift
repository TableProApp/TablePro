import Foundation

/// Oracle refuses a `;` after a statement sent on its own, and needs the one that ends a PL/SQL unit.
public enum OracleStatementTerminator {
    private static let plainStatements: Set<String> = ["ALTER", "COMMENT", "DROP", "TRUNCATE", "GRANT", "REVOKE", "RENAME"]
    private static let plainCreations: Set<String> = ["TABLE", "INDEX", "UNIQUE", "BITMAP"]

    /// Only the definitions that never hold PL/SQL lose the `;` a script puts after them. Anything else is returned as
    /// it was written.
    public static func removed(from statement: String) -> String {
        let words = statement
            .prefix(200)
            .split(maxSplits: 2, whereSeparator: \.isWhitespace)
            .prefix(2)
            .map { $0.uppercased() }
        guard let verb = words.first,
              plainStatements.contains(verb)
                || (verb == "CREATE" && words.count > 1 && plainCreations.contains(words[1])) else { return statement }
        let trimmed = statement.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasSuffix(";") else { return statement }
        return String(trimmed.dropLast())
    }
}
