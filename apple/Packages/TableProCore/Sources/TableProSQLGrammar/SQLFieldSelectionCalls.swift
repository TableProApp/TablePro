import Foundation

// When no column is called what follows a period, PostgreSQL takes that name for a function and hands it what stands
// in front, so `(1234).pg_cancel_backend` and `pids[1].pg_cancel_backend` run `pg_cancel_backend(...)` with no
// parenthesis to find the call by. `p.pg_cancel_backend`, a name after a dotted name, calls the function on a row of
// `p`; those count only with `ofRows`. A dotted name where a table goes selects nothing. `$1.f` is left out: a
// statement sent as text has no parameter bound. One pass over the tokens, so a long dotted chain costs no more than
// its length.
extension SQLFunctionCallScanner {
    // In a call found here, `parenthesis` is where the name ends.
    static func fieldSelectionCalls(
        in source: NSString,
        code: NSString,
        tokens: [TSQLTokens.Token],
        grammar: SQLLexicalGrammar,
        ofRows: Bool
    ) -> [Call] {
        var calls: [Call] = []
        // The first token of the dotted name each token ends, or nil when the chain is selected from a value.
        var heads = [Int?](repeating: nil, count: tokens.count)
        var lastOpenAtDepth: [Int] = []
        for index in tokens.indices {
            let token = tokens[index]
            if token.kind == .open {
                while lastOpenAtDepth.count <= token.depth {
                    lastOpenAtDepth.append(index)
                }
                lastOpenAtDepth[token.depth] = index
                continue
            }
            guard isNamePart(token) else { continue }
            guard isPeriod(tokens, at: index - 1, in: code) else {
                heads[index] = index
                continue
            }
            heads[index] = index >= 2 && isNamePart(tokens[index - 2]) ? heads[index - 2] : nil
            guard !(tokens.indices.contains(index + 1) && tokens[index + 1].kind == .open) else { continue }
            if let head = heads[index] {
                guard ofRows, !namesTable(tokens, at: head, lastOpenAtDepth: lastOpenAtDepth) else { continue }
            }
            calls.append(selection(at: index, source: source, code: code, tokens: tokens, grammar: grammar))
        }
        return calls
    }

    private static let ampersandUnit = UInt16(UnicodeScalar("&").value)
    private static let escapeMarkers: Set<UInt16> = [UInt16(UnicodeScalar("U").value), UInt16(UnicodeScalar("u").value)]

    // Whatever the context, the name after one of these is a table's.
    private static let tableIntroducers: Set<String> = ["JOIN", "INTO", "UPDATE"]

    private static func isNamePart(_ token: TSQLTokens.Token) -> Bool {
        switch token.kind {
        case .word, .name, .quoted: true
        default: false
        }
    }

    private static func isPeriod(_ tokens: [TSQLTokens.Token], at index: Int, in code: NSString) -> Bool {
        tokens.indices.contains(index) && tokens[index].kind == .other
            && code.character(at: tokens[index].location) == SQLTokenCursor.period
    }

    // `FROM shop.schedule` names a table. The FROM inside `TRIM(FROM p.f)`, `EXTRACT(epoch FROM p.f)`, `SUBSTRING` or
    // `OVERLAY` has a value after it, and its parenthesis does not open on SELECT; so does `x IS DISTINCT FROM p.f`.
    private static func namesTable(_ tokens: [TSQLTokens.Token], at head: Int, lastOpenAtDepth: [Int]) -> Bool {
        guard head > 0, let introducer = tokens[head - 1].word else { return false }
        if tableIntroducers.contains(introducer) { return true }
        guard introducer == "FROM", !(head > 1 && tokens[head - 2].word == "DISTINCT") else { return false }
        let depth = tokens[head - 1].depth
        guard depth > 0 else { return true }
        guard lastOpenAtDepth.indices.contains(depth - 1) else { return false }
        let open = lastOpenAtDepth[depth - 1]
        return tokens.indices.contains(open + 1) && tokens[open + 1].word == "SELECT"
    }

    private static func selection(
        at index: Int,
        source: NSString,
        code: NSString,
        tokens: [TSQLTokens.Token],
        grammar: SQLLexicalGrammar
    ) -> Call {
        let start = tokens[index].location
        guard tokens[index].kind == .quoted else {
            var end = start
            while end < code.length, isIdentifierUnit(code.character(at: end)) {
                end += 1
            }
            // The escapes of a `U&"name"` are not decoded here, so which function it names is unknown.
            let isEscaped = end == start + 1 && escapeMarkers.contains(code.character(at: start))
                && end + 1 < code.length && code.character(at: end) == ampersandUnit
                && source.character(at: end + 1) == SqlLexer.doubleQuote
            let name = code.substring(with: NSRange(location: start, length: end - start))
            return Call(callee: isEscaped ? .unnamed : .named(name, start: start), parenthesis: end)
        }
        // Only `"` quotes a name on these engines, and a name holding a quote or a backslash is not read here.
        guard let span = SQLNonCodeSpan.span(at: start, in: source, grammar: grammar),
              source.character(at: start) == SqlLexer.doubleQuote, span.isTerminated
        else { return Call(callee: .unnamed, parenthesis: start) }
        let body = source.substring(with: NSRange(location: start + 1, length: max(0, span.contentEnd - start - 1)))
        guard !body.utf16.contains(where: { $0 == SqlLexer.doubleQuote || $0 == SqlLexer.backslash }) else {
            return Call(callee: .unnamed, parenthesis: span.end)
        }
        return Call(callee: .named(body, start: start), parenthesis: span.end)
    }
}
