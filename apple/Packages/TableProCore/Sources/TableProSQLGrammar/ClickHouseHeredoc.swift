import Foundation

// ClickHouse's `$tag$ ... $tag$`, read as `Lexer.cpp` reads it. A `$` that starts a token opens one when its tag runs to
// the next `$` and the whole opener comes back later; a tag holds ASCII letters, digits and `_`, or any text on
// releases before that rule. A `$` whose closer never comes is code. A word that starts with a letter, `_` or a `$`
// followed by a word character runs on through `$`, and a number stops before one, so `a$$x$$` is a name and `1$$x$$`
// a number and a heredoc.
enum ClickHouseHeredoc {
    private static let dollar = SqlDollarQuote.dollar
    private static let digitZero = UInt16(UnicodeScalar("0").value)

    static func span(at index: Int, in text: NSString, anyTag: Bool) -> SQLNonCodeSpan.Span? {
        guard startsToken(at: index, in: text), var last = body(at: index, in: text, anyTag: anyTag) else {
            return nil
        }
        let length = text.length
        var newlines = last.newlines
        // A walk back from a later `$` cannot see where this heredoc closed, so the tokens up to the next one the walk
        // reads alike are read here: a number glued on, a lone `$`, and a heredoc right after either.
        var cursor = last.end
        while cursor < length {
            var next = cursor
            if isDigit(text.character(at: next)) {
                while next < length, isWordUnit(text.character(at: next)) {
                    next += 1
                }
            }
            guard next < length, text.character(at: next) == dollar else { break }
            if let following = body(at: next, in: text, anyTag: anyTag) {
                newlines += following.newlines
                last = following
                cursor = following.end
                continue
            }
            guard next + 1 < length, text.character(at: next + 1) == dollar else { break }
            cursor = next + 1
        }
        return SQLNonCodeSpan.Span(
            kind: .quoted,
            start: index,
            end: last.end,
            contentEnd: last.closer,
            newlines: newlines,
            isTerminated: true
        )
    }

    // Whether more text could still close a heredoc the `$` at `index` opens.
    static func mayOpen(at index: Int, in text: NSString, anyTag: Bool) -> Bool {
        guard startsToken(at: index, in: text) else { return false }
        let length = text.length
        var tagEnd = index + 1
        while tagEnd < length, text.character(at: tagEnd) != dollar {
            if !anyTag, !isWordUnit(text.character(at: tagEnd)) { return false }
            tagEnd += 1
        }
        guard tagEnd < length else { return true }
        let opener = text.substring(with: NSRange(location: index, length: tagEnd - index + 1))
        return SqlLexer.heredocCloser(text, opener: opener, from: tagEnd + 1, length: length) == nil
    }

    // How many `$` in `text` start a token with a tag after them, each one a search for its closer.
    static func openerCount(in text: NSString, limit: Int) -> Int {
        let length = text.length
        var count = 0
        var run = 0
        var index = 0
        while index < length {
            guard text.character(at: index) == dollar else {
                run = 0
                index += 1
                continue
            }
            run += 1
            // A long run of `$` makes every walk back long, and no query needs one.
            guard run <= limit else { return limit + 1 }
            if startsToken(at: index, in: text), nextDollar(after: index, in: text) != nil {
                count += 1
                if count > limit { return count }
            }
            index += 1
        }
        return count
    }

    // Whether ClickHouse starts a token at the `$` at `index`, read back over the ASCII words and `$` before it: a run
    // of lone `$`, after nothing or after a number, starts one, and anything inside a name does not.
    static func startsToken(at index: Int, in text: NSString) -> Bool {
        var cursor = index - 1
        while cursor >= 0, text.character(at: cursor) == dollar {
            cursor -= 1
        }
        var start = cursor
        while start >= 0, isWordUnit(text.character(at: start)) {
            start -= 1
        }
        guard start < cursor else { return true }
        if start >= 0, text.character(at: start) == dollar { return false }
        return isDigit(text.character(at: start + 1))
    }

    private struct Body {
        let closer: Int
        let end: Int
        let newlines: Int
    }

    private static func body(at index: Int, in text: NSString, anyTag: Bool) -> Body? {
        let length = text.length
        guard let tagEnd = tagEnd(after: index, in: text, anyTag: anyTag) else { return nil }
        let openerLength = tagEnd - index + 1
        let opener = text.substring(with: NSRange(location: index, length: openerLength))
        guard let closer = SqlLexer.heredocCloser(text, opener: opener, from: tagEnd + 1, length: length) else {
            return nil
        }
        let end = closer + openerLength
        var newlines = 0
        for offset in index..<end where text.character(at: offset) == SqlLexer.newline {
            newlines += 1
        }
        return Body(closer: closer, end: end, newlines: newlines)
    }

    private static func tagEnd(after index: Int, in text: NSString, anyTag: Bool) -> Int? {
        guard let end = nextDollar(after: index, in: text) else { return nil }
        guard !anyTag else { return end }
        for offset in (index + 1)..<end where !isWordUnit(text.character(at: offset)) {
            return nil
        }
        return end
    }

    private static func nextDollar(after index: Int, in text: NSString) -> Int? {
        let from = index + 1
        guard from < text.length else { return nil }
        let found = text.range(of: "$", options: .literal, range: NSRange(location: from, length: text.length - from))
        return found.location == NSNotFound ? nil : found.location
    }

    private static func isWordUnit(_ unit: UInt16) -> Bool {
        SqlDollarQuote.isIdentifierPart(unit)
    }

    private static func isDigit(_ unit: UInt16) -> Bool {
        unit >= digitZero && unit <= digitZero + 9
    }
}
