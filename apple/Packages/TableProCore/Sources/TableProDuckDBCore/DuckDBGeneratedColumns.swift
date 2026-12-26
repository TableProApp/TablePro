import Foundation
import TableProSQLGrammar

// DuckDB's catalog has no flag for a generated column and lists its expression as the column's default. The CREATE TABLE
// text it writes from the catalog tells them apart: `name type GENERATED ALWAYS AS(expression)`.
public enum DuckDBGeneratedColumns {
    // Each generated column's expression, by the UTF-8 bytes of the name: a table can hold two names that String equates.
    public static func expressions(inCreateStatement sql: String) -> [[UInt8]: String] {
        let text = sql as NSString
        var cursor = SQLTokenCursor(text, grammar: SQLLexicalProfile.curated(forDatabaseTypeId: "DuckDB")?.grammar ?? .ansi)
        var expressions: [[UInt8]: String] = [:]
        var name: String?
        var startsColumn = false
        var clause: [String] = []

        while let token = cursor.next() {
            if token.isSymbol(SQLTokenCursor.closeParen), cursor.parenDepth == 0 { break }
            if token.isSymbol(SQLTokenCursor.openParen) {
                if cursor.parenDepth == 1 {
                    startsColumn = true
                } else if cursor.parenDepth == 2, clause.suffix(3) == ["GENERATED", "ALWAYS", "AS"], let name {
                    let start = cursor.location
                    while let inner = cursor.next() {
                        guard inner.isSymbol(SQLTokenCursor.closeParen), cursor.parenDepth == 1 else { continue }
                        let range = NSRange(location: start, length: cursor.tokenRange.location - start)
                        expressions[Array(name.utf8)] = text.substring(with: range)
                        break
                    }
                }
                clause = []
                continue
            }
            guard cursor.parenDepth == 1 else { continue }
            if startsColumn {
                startsColumn = false
                name = columnName(token, text: cursor.lastTokenText)
                clause = []
            } else if token.isSymbol(SQLTokenCursor.comma) {
                startsColumn = true
            } else if let word = token.word {
                clause.append(word)
            } else {
                clause = []
            }
        }
        return expressions
    }

    private static func columnName(_ token: SQLTokenCursor.Token, text: String) -> String? {
        switch token {
        case .word: return text
        case .quotedIdentifier(let name): return name
        case .literal, .symbol: return nil
        }
    }
}
