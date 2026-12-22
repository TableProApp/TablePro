import Foundation

// The parts of a statement that opens with a WITH list: each CTE body and the statement the list belongs to. Nil when
// the text after WITH is not a list this reader knows, which a gate counts as a write.
//
// A CTE is `name [(columns)] AS [NOT] [MATERIALIZED] (body)`, with PostgreSQL's SEARCH and CYCLE clauses after it, or
// ClickHouse's `expression AS alias`.
public enum SQLCommonTableExpressions {
    public struct Reading: Equatable, Sendable {
        public let bodies: [NSRange]
        public let mainStatement: Int
    }

    private static let searchClauseWords: Set<String> = ["SEARCH", "CYCLE"]

    public static func read(_ statement: String, grammar: SQLLexicalGrammar) -> Reading? {
        let text = statement as NSString
        let code = SQLCodeProjection.code(of: statement, grammar: grammar) as NSString
        let tokens = TSQLTokens.read(text, code: code, grammar: grammar)
        guard let with = tokens.firstIndex(where: { $0.kind != .open }), tokens[with].word == "WITH" else { return nil }
        let depth = tokens[with].depth
        var index = with + 1
        if tokens.indices.contains(index), tokens[index].word == "RECURSIVE" { index += 1 }
        var bodies: [NSRange] = []

        func closing(_ open: Int) -> Int? {
            tokens[(open + 1)...].firstIndex { $0.kind == .close && $0.depth == tokens[open].depth }
        }

        while true {
            guard let alias = tokens[index...].firstIndex(where: { $0.depth == depth && $0.word == "AS" }),
                  alias > index, tokens.indices.contains(alias + 1)
            else { return nil }
            var cursor = alias + 1
            for modifier in ["NOT", "MATERIALIZED"]
            where tokens.indices.contains(cursor) && tokens[cursor].word == modifier {
                cursor += 1
            }
            guard tokens.indices.contains(cursor) else { return nil }
            let hasBody = tokens[cursor].kind == .open
            if hasBody {
                guard isNamed(tokens[index..<alias]), let close = closing(cursor) else { return nil }
                let start = tokens[cursor].location + 1
                bodies.append(NSRange(location: start, length: tokens[close].location - start))
                cursor = close + 1
                while tokens.indices.contains(cursor), tokens[cursor].word.map(searchClauseWords.contains) == true {
                    cursor = endOfSearchClause(from: cursor, depth: depth, tokens: tokens, code: code)
                }
            } else {
                guard cursor == alias + 1, isAlias(tokens[cursor]) else { return nil }
                cursor += 1
            }
            guard tokens.indices.contains(cursor) else { return nil }
            if tokens[cursor].kind == .comma, tokens[cursor].depth == depth {
                index = cursor + 1
                guard tokens.indices.contains(index) else { return nil }
                continue
            }
            // `(SELECT 1) UNION (SELECT 2)` may follow a body, never an alias.
            guard tokens[cursor].word != nil || (hasBody && tokens[cursor].kind == .open) else { return nil }
            return Reading(bodies: bodies, mainStatement: tokens[cursor].location)
        }
    }

    // A CTE's name, quoted or not, and its column list.
    private static func isNamed(_ head: ArraySlice<TSQLTokens.Token>) -> Bool {
        guard let name = head.first, isAlias(name) else { return false }
        let columns = head.dropFirst()
        guard let open = columns.first else { return true }
        return open.kind == .open && columns.last?.kind == .close && columns.last?.depth == open.depth
    }

    private static func isAlias(_ token: TSQLTokens.Token) -> Bool {
        switch token.kind {
        case .word, .name, .quoted: return true
        default: return false
        }
    }

    // `SEARCH DEPTH FIRST BY a, b SET ord` ends at the name after SET, and `CYCLE a, b SET seen [TO x DEFAULT y]
    // USING path` at the name after USING; the commas between them list columns. A column may be named SET and none
    // USING, which PostgreSQL reserves, so the SET that closes the columns is the word right after the last one. A
    // clause spelled any other way, or one where the engine may end a word where the tokens do not, has no end, and
    // the list stays unread.
    private static func endOfSearchClause(
        from start: Int,
        depth: Int,
        tokens: [TSQLTokens.Token],
        code: NSString
    ) -> Int {
        func word(_ index: Int) -> String? { tokens.indices.contains(index) ? tokens[index].word : nil }
        let isSearch = tokens[start].word == "SEARCH"
        if isSearch {
            guard word(start + 1).map(searchOrders.contains) == true, word(start + 2) == "FIRST",
                  word(start + 3) == "BY"
            else { return tokens.count }
        }
        guard let set = endOfColumnList(from: start + (isSearch ? 4 : 1), tokens: tokens), word(set) == "SET" else {
            return tokens.count
        }
        var name = set + 1
        if !isSearch {
            guard let using = tokens[name...].firstIndex(where: { $0.depth == depth && $0.word == "USING" }) else {
                return tokens.count
            }
            name = using + 1
        }
        guard tokens.indices.contains(name + 1), isAlias(tokens[name]),
              endsWordsWhereTheEngineDoes(code, from: tokens[start].location, to: tokens[name + 1].location)
        else { return tokens.count }
        return name + 1
    }

    private static let searchOrders: Set<String> = ["DEPTH", "BREADTH"]
    private static let columnOrders: Set<String> = ["ASC", "DESC"]
    private static let nullsPlaces: Set<String> = ["FIRST", "LAST"]

    // The token after `name, name`. A column is one token whatever it spells, so a word of the clause can be one.
    // Oracle may order a SEARCH column with `DESC NULLS LAST`.
    private static func endOfColumnList(from start: Int, tokens: [TSQLTokens.Token]) -> Int? {
        func word(_ index: Int) -> String? { tokens.indices.contains(index) ? tokens[index].word : nil }
        var cursor = start
        while true {
            guard tokens.indices.contains(cursor), isAlias(tokens[cursor]) else { return nil }
            cursor += 1
            if word(cursor).map(columnOrders.contains) == true { cursor += 1 }
            if word(cursor) == "NULLS", word(cursor + 1).map(nullsPlaces.contains) == true { cursor += 2 }
            guard tokens.indices.contains(cursor), tokens[cursor].kind == .comma else { return cursor }
            cursor += 1
        }
    }

    // PostgreSQL takes any character outside ASCII as part of a name, a no-break space or a euro sign too, so
    // `SET ord\u{A0}values` is one column there and two words here. Only a letter outside ASCII is a word's for both.
    private static func endsWordsWhereTheEngineDoes(_ code: NSString, from start: Int, to end: Int) -> Bool {
        var index = start
        while index < end {
            guard code.character(at: index) >= 0x80 else {
                index += 1
                continue
            }
            guard let scalar = StatementBlank.scalar(in: code, at: index), scalar.properties.isAlphabetic else {
                return false
            }
            index += scalar.utf16.count
        }
        return true
    }
}
