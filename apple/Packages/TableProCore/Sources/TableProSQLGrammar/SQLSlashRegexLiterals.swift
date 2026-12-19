import Foundation

// In SurrealQL a `/` opens a regex where a value may stand and divides anywhere else, which only the engine's parser
// can tell, and a regex runs to the next `/` no backslash escapes, so `/'/` opens no string and `/;/` ends nothing. Not
// measured. Reading every `/` as a division still shows every word the engine runs, as long as past the first `/` in
// code no literal or comment holds a `/` and no statement ends before the last `/`: a literal or comment with no `/`
// closes before any regex around it can, and both readings are in code again where the regex ends. A text breaking
// either condition is one no reading here follows.
enum SQLSlashRegexLiterals {
    static func mayHideCode(in text: String, grammar: SQLLexicalGrammar) -> Bool {
        guard grammar.contains(.slashRegexLiterals) else { return false }
        let source = text as NSString
        let lastSlash = source.range(of: "/", options: [.literal, .backwards]).location
        guard lastSlash != NSNotFound else { return false }
        var followsSlash = false
        var index = 0
        while index <= lastSlash {
            if let span = SQLNonCodeSpan.span(at: index, in: source, grammar: grammar) {
                let end = max(span.end, index + 1)
                // The `/` of a `//` or a `/*` opener counts: a regex may end right there.
                if followsSlash, holdsSlash(source, from: index, to: end) { return true }
                index = end
                continue
            }
            let unit = source.character(at: index)
            if followsSlash, unit == SqlLexer.semicolon { return true }
            followsSlash = followsSlash || unit == SqlLexer.slash
            index += 1
        }
        return false
    }

    private static func holdsSlash(_ source: NSString, from start: Int, to end: Int) -> Bool {
        let range = NSRange(location: start, length: end - start)
        return source.range(of: "/", options: .literal, range: range).location != NSNotFound
    }
}
