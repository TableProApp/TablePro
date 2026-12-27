import Foundation

/// The character level pieces every SQL scanner is built from: which UTF-16 units matter, and how far one comment,
/// quoted string or dollar quoted body runs once its kind is known.
///
/// Which kind starts at an offset is ``SQLNonCodeSpan``'s decision, made from an ``SQLLexicalGrammar``; these
/// functions only run a span to its end. Offsets are UTF-16 units, so an `NSString` can be walked in constant time per
/// character.
public enum SqlLexer {
    public static let space = UInt16(UnicodeScalar(" ").value)
    public static let tab = UInt16(UnicodeScalar("\t").value)
    public static let newline = UInt16(UnicodeScalar("\n").value)
    public static let carriageReturn = UInt16(UnicodeScalar("\r").value)
    public static let formFeed: UInt16 = 0x0C
    public static let verticalTab: UInt16 = 0x0B
    public static let wideDash: UInt16 = 0xFF0D
    public static let wideSlash: UInt16 = 0xFF0F
    public static let singleQuote = UInt16(UnicodeScalar("'").value)
    public static let doubleQuote = UInt16(UnicodeScalar("\"").value)
    public static let backtick = UInt16(UnicodeScalar("`").value)
    public static let backslash = UInt16(UnicodeScalar("\\").value)
    public static let dash = UInt16(UnicodeScalar("-").value)
    public static let slash = UInt16(UnicodeScalar("/").value)
    public static let star = UInt16(UnicodeScalar("*").value)
    public static let hash = UInt16(UnicodeScalar("#").value)
    public static let semicolon = UInt16(UnicodeScalar(";").value)
    public static let openParen = UInt16(UnicodeScalar("(").value)
    public static let closeParen = UInt16(UnicodeScalar(")").value)
    public static let exclamationMark = UInt16(UnicodeScalar("!").value)
    public static let smallQ = UInt16(UnicodeScalar("q").value)
    public static let capitalQ = UInt16(UnicodeScalar("Q").value)
    public static let smallN = UInt16(UnicodeScalar("n").value)
    public static let capitalN = UInt16(UnicodeScalar("N").value)
    public static let openAngleQuote: UInt16 = 0x27E8
    public static let closeAngleQuote: UInt16 = 0x27E9
    public static let openCurlySingleQuote: UInt16 = 0x2018
    public static let closeCurlySingleQuote: UInt16 = 0x2019
    public static let openCurlyDoubleQuote: UInt16 = 0x201C
    public static let closeCurlyDoubleQuote: UInt16 = 0x201D
    public static let unicodeLineBreaks: Set<UInt16> = [0x0085, 0x2028, 0x2029]
    private static let openBracket = UInt16(UnicodeScalar("[").value)
    private static let closeBracket = UInt16(UnicodeScalar("]").value)
    private static let openBrace = UInt16(UnicodeScalar("{").value)
    private static let closeBrace = UInt16(UnicodeScalar("}").value)
    private static let lessThan = UInt16(UnicodeScalar("<").value)
    private static let greaterThan = UInt16(UnicodeScalar(">").value)
    private static let delete = UInt16(UnicodeScalar("\u{7F}").value)

    /// How far a scan ran, and how many lines it crossed. A caller that does not track lines ignores `newlines`.
    /// `isClosed` is false when the text ended before the closing delimiter.
    public struct Span: Sendable {
        public let next: Int
        public let newlines: Int
        public let isClosed: Bool

        public init(next: Int, newlines: Int, isClosed: Bool = true) {
            self.next = next
            self.newlines = newlines
            self.isClosed = isClosed
        }
    }

    public static func isWhitespace(_ character: UInt16) -> Bool {
        character == space || character == tab || character == newline || character == carriageReturn
    }

    // What may stand around the `/` of a line that holds nothing else.
    public static func isLineBlank(_ character: UInt16) -> Bool {
        character == space || character == tab || character == carriageReturn || character == verticalTab
            || character == formFeed
    }

    public static func isQuote(_ character: UInt16) -> Bool {
        character == singleQuote || character == doubleQuote || character == backtick
    }

    public static func startsLineComment(_ text: NSString, at offset: Int, length: Int) -> Bool {
        text.character(at: offset) == dash && offset + 1 < length && text.character(at: offset + 1) == dash
    }

    public static func startsBlockComment(_ text: NSString, at offset: Int, length: Int) -> Bool {
        text.character(at: offset) == slash && offset + 1 < length && text.character(at: offset + 1) == star
    }

    public static func startsWideLineComment(_ text: NSString, at offset: Int, length: Int) -> Bool {
        text.character(at: offset) == wideDash && offset + 1 < length && text.character(at: offset + 1) == dash
    }

    public static func startsWideBlockComment(_ text: NSString, at offset: Int, length: Int) -> Bool {
        text.character(at: offset) == wideSlash && offset + 1 < length && text.character(at: offset + 1) == star
    }

    /// A MySQL conditional comment, whose body is executed rather than ignored.
    public static func startsConditionalComment(_ text: NSString, at offset: Int, length: Int) -> Bool {
        startsBlockComment(text, at: offset, length: length)
            && offset + 2 < length
            && text.character(at: offset + 2) == exclamationMark
    }

    /// The offset of the newline that ends the line, or the end of the document.
    public static func endOfLine(_ text: NSString, from offset: Int, length: Int) -> Int {
        var cursor = min(offset, length)
        while cursor < length, text.character(at: cursor) != newline {
            cursor += 1
        }
        return cursor
    }

    /// Runs past `*/`, or to the end of the document when the comment is never closed.
    public static func skipBlockComment(_ text: NSString, from offset: Int, length: Int) -> Span {
        var cursor = offset + 2
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if character == star, cursor + 1 < length, text.character(at: cursor + 1) == slash {
                return Span(next: cursor + 2, newlines: newlines)
            }
            cursor += 1
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    public static func skipNestedBlockComment(_ text: NSString, from offset: Int, length: Int) -> Span {
        var cursor = offset + 2
        var depth = 1
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if startsBlockComment(text, at: cursor, length: length) {
                depth += 1
                cursor += 2
                continue
            }
            if character == star, cursor + 1 < length, text.character(at: cursor + 1) == slash {
                depth -= 1
                cursor += 2
                guard depth > 0 else { return Span(next: cursor, newlines: newlines) }
                continue
            }
            cursor += 1
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    /// Runs past the closing quote, or to the end of the document when the string is never closed.
    ///
    /// A doubled quote always escapes. A backslash only escapes where the grammar says it does, so `'a\'` ends the
    /// string on PostgreSQL and continues it on MySQL.
    public static func skipQuotedString(
        _ text: NSString,
        from offset: Int,
        quote: UInt16,
        length: Int,
        backslashEscapes: Bool
    ) -> Span {
        var cursor = offset + 1
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if backslashEscapes, character == backslash, cursor + 1 < length {
                cursor += 2
                continue
            }
            if character == quote {
                if cursor + 1 < length, text.character(at: cursor + 1) == quote {
                    cursor += 2
                    continue
                }
                return Span(next: cursor + 1, newlines: newlines)
            }
            cursor += 1
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    /// Runs past an Oracle `q'<delim>...<delim>'` literal, or its national form `nq'...'`, when one starts at
    /// `offset`.
    ///
    /// The body ends at the closing delimiter followed by a quote, so `q'[it's]'` is one literal although a plain scan
    /// would end it at `it'`. Bracket-like delimiters close with their partner. The delimiter is one character, which
    /// is two units outside the Basic Multilingual Plane, so `bodyStart` and `bodyEnd` say where the text between the
    /// delimiters lies. Returns nil when `offset` does not start one; a caller must only ask at the start of a word,
    /// because `xq'` is an identifier followed by a string.
    public static func skipAlternativeQuotedString(
        _ text: NSString,
        at offset: Int,
        length: Int
    ) -> (bodyStart: Int, bodyEnd: Int, span: Span)? {
        var cursor = offset
        let first = text.character(at: cursor)
        if first == smallN || first == capitalN {
            cursor += 1
        }
        guard cursor + 2 < length else { return nil }
        let prefix = text.character(at: cursor)
        guard prefix == smallQ || prefix == capitalQ, text.character(at: cursor + 1) == singleQuote else { return nil }
        let opener = text.character(at: cursor + 2)
        guard !isWhitespace(opener) else { return nil }
        let closer = alternativeQuoteCloser(for: opener)
        // A delimiter outside the BMP is a surrogate pair: the literal closes at both units followed by the quote.
        var closerTrail: UInt16?
        if UTF16.isLeadSurrogate(opener), cursor + 3 < length, UTF16.isTrailSurrogate(text.character(at: cursor + 3)) {
            closerTrail = text.character(at: cursor + 3)
        }
        let closerLength = closerTrail == nil ? 1 : 2
        cursor += 2 + closerLength
        let bodyStart = cursor
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            let quote = cursor + closerLength
            if character == closer, quote < length, text.character(at: quote) == singleQuote,
               closerTrail == nil || text.character(at: cursor + 1) == closerTrail {
                return (bodyStart, cursor, Span(next: quote + 1, newlines: newlines))
            }
            cursor += 1
        }
        return (bodyStart, length, Span(next: length, newlines: newlines, isClosed: false))
    }

    private static func alternativeQuoteCloser(for opener: UInt16) -> UInt16 {
        switch opener {
        case openBracket: return closeBracket
        case openParen: return closeParen
        case openBrace: return closeBrace
        case lessThan: return greaterThan
        default: return opener
        }
    }

    /// Runs to the closing `$tag$`. `bodyEnd` is where the body stops, `next` is past the closing tag.
    public static func skipDollarQuotedBody(
        _ text: NSString,
        from bodyStart: Int,
        tag: String,
        length: Int
    ) -> (bodyEnd: Int, span: Span) {
        var cursor = bodyStart
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if character == SqlDollarQuote.dollar,
               SqlDollarQuote.matchesClose(at: cursor, tag: tag, in: text, bufLen: length) {
                let next = cursor + (tag as NSString).length + 2
                return (cursor, Span(next: next, newlines: newlines))
            }
            cursor += 1
        }
        return (length, Span(next: length, newlines: newlines, isClosed: false))
    }

    // ClickHouse ends `‘...’` and `“...”` at the first matching closer: no escape, no doubling.
    public static func skipCurlyQuoted(_ text: NSString, from offset: Int, length: Int) -> Span {
        let closer = text.character(at: offset) == openCurlySingleQuote ? closeCurlySingleQuote : closeCurlyDoubleQuote
        var cursor = offset + 1
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if character == closer {
                return Span(next: cursor + 1, newlines: newlines)
            }
            cursor += 1
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    // Where the first `opener` after `from` starts, compared unit by unit as ClickHouse compares bytes.
    public static func heredocCloser(_ text: NSString, opener: String, from: Int, length: Int) -> Int? {
        guard from < length else { return nil }
        let found = text.range(of: opener, options: .literal, range: NSRange(location: from, length: length - from))
        return found.location == NSNotFound ? nil : found.location
    }

    /// Whether `--` at `offset` starts a comment. MySQL and MariaDB read `--` as a comment only when a space or a
    /// control character follows it, measured on 8.4 and 11.8 as `SELECT 1--1` returning 2. Both ask `my_iscntrl`,
    /// which answers yes for U+007F as it does for everything below the space.
    public static func startsDashComment(_ text: NSString, at offset: Int, length: Int, needsWhitespace: Bool) -> Bool {
        guard startsLineComment(text, at: offset, length: length) else { return false }
        guard needsWhitespace, offset + 2 < length else { return true }
        let next = text.character(at: offset + 2)
        return next <= space || next == delete
    }

    /// Whether `//` starts at `offset`.
    public static func startsDoubleSlash(_ text: NSString, at offset: Int, length: Int) -> Bool {
        text.character(at: offset) == slash && offset + 1 < length && text.character(at: offset + 1) == slash
    }

    /// The offset of the line break that ends a line comment, or the end of the document.
    public static func endOfLineComment(
        _ text: NSString,
        from offset: Int,
        length: Int,
        carriageReturnEnds: Bool,
        formFeedEnds: Bool,
        unicodeLineBreaksEnd: Bool = false
    ) -> Int {
        var cursor = min(offset, length)
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline || (carriageReturnEnds && character == carriageReturn)
                || (formFeedEnds && character == formFeed)
                || (unicodeLineBreaksEnd && unicodeLineBreaks.contains(character)) {
                return cursor
            }
            cursor += 1
        }
        return cursor
    }

    /// The length of a MySQL `/*!NNNNN` or MariaDB `/*M!NNNNN` opener at `offset`, or nil when none starts there. Both
    /// servers read a lowercase `/*m!` as a plain comment.
    public static func executableCommentOpenerLength(_ text: NSString, at offset: Int, length: Int) -> Int? {
        guard startsBlockComment(text, at: offset, length: length) else { return nil }
        var cursor = offset + 2
        if cursor < length, text.character(at: cursor) == capitalM {
            cursor += 1
        }
        guard cursor < length, text.character(at: cursor) == exclamationMark else { return nil }
        cursor += 1
        while cursor < length, isDigit(text.character(at: cursor)) {
            cursor += 1
        }
        return cursor - offset
    }

    /// Runs past a `[...]` identifier. With `doubledCloseEscapes`, `]]` stands for one `]`, as T-SQL reads it; SQLite
    /// ends the identifier at the first `]`.
    public static func skipBracketedIdentifier(
        _ text: NSString,
        from offset: Int,
        length: Int,
        doubledCloseEscapes: Bool
    ) -> Span {
        var cursor = offset + 1
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            guard character == closeBracket else {
                cursor += 1
                continue
            }
            guard doubledCloseEscapes, cursor + 1 < length, text.character(at: cursor + 1) == closeBracket else {
                return Span(next: cursor + 1, newlines: newlines)
            }
            cursor += 2
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    /// Runs past a SurrealQL `⟨...⟩` identifier, which the first `⟩` a backslash does not escape ends. A doubled `⟩`
    /// escapes nothing.
    public static func skipAngleQuotedIdentifier(
        _ text: NSString,
        from offset: Int,
        length: Int,
        backslashEscapes: Bool
    ) -> Span {
        var cursor = offset + 1
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if backslashEscapes, character == backslash, cursor + 1 < length {
                cursor += 2
                continue
            }
            if character == closeAngleQuote {
                return Span(next: cursor + 1, newlines: newlines)
            }
            cursor += 1
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    /// Whether three of `quote` start at `offset`, which opens a GoogleSQL triple-quoted literal.
    public static func startsTripleQuote(_ text: NSString, at offset: Int, length: Int) -> Bool {
        let quote = text.character(at: offset)
        guard quote == singleQuote || quote == doubleQuote, offset + 2 < length else { return false }
        return text.character(at: offset + 1) == quote && text.character(at: offset + 2) == quote
    }

    /// Runs past a triple-quoted literal starting at `offset`, which only three of its own quote end.
    public static func skipTripleQuotedString(
        _ text: NSString,
        from offset: Int,
        length: Int,
        backslashEscapes: Bool
    ) -> Span {
        let quote = text.character(at: offset)
        var cursor = offset + 3
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == newline {
                newlines += 1
            }
            if backslashEscapes, character == backslash, cursor + 1 < length {
                cursor += 2
                continue
            }
            if character == quote, cursor + 2 < length,
               text.character(at: cursor + 1) == quote, text.character(at: cursor + 2) == quote {
                return Span(next: cursor + 3, newlines: newlines)
            }
            cursor += 1
        }
        return Span(next: length, newlines: newlines, isClosed: false)
    }

    /// Runs past SQLite's Tcl-style parameter `$name(...)`, `@name(...)`, `:name(...)` or `#name(...)` starting at
    /// `offset`, or returns nil when none starts there.
    ///
    /// SQLite's tokenizer takes everything from the `(` to the first `)` or whitespace as part of the name, quotes
    /// and semicolons included, so `$a('); DROP TABLE t; --'` is the parameter `$a(')` followed by a `DROP` the server
    /// runs, measured on 3.54 for all four prefixes. A name that meets whitespace first is an illegal token, which ends
    /// where the whitespace starts. Whitespace is what `sqlite3Isspace` answers for: any other control character but
    /// U+0000, where SQLite stops reading, is one more character of the name, so `$a(\u{01}')` is a whole parameter.
    /// `::` continues a name, as in `$a::b(...)`. A `$` inside a word starts no parameter: `a$b(` is the name `a$b`
    /// and a `(`.
    public static func skipParenthesizedParameterName(_ text: NSString, at offset: Int, length: Int) -> Span? {
        guard var cursor = parameterNameEnd(text, at: offset, length: length),
              cursor > offset + 1, cursor < length, text.character(at: cursor) == openParen
        else {
            return nil
        }
        cursor += 1
        while cursor < length {
            let character = text.character(at: cursor)
            if character == closeParen {
                return Span(next: cursor + 1, newlines: 0)
            }
            if character == 0 || isSQLiteSpace(character) {
                return Span(next: cursor, newlines: 0, isClosed: false)
            }
            cursor += 1
        }
        return Span(next: length, newlines: 0, isClosed: false)
    }

    // Where a Tcl-style parameter's name ends, before its `(`; nil when no parameter starts at `offset`.
    public static func parameterNameEnd(_ text: NSString, at offset: Int, length: Int) -> Int? {
        guard parameterPrefixes.contains(text.character(at: offset)), !continuesSQLiteWord(text, at: offset) else {
            return nil
        }
        var cursor = offset + 1
        while cursor < length {
            let character = text.character(at: cursor)
            if isSQLiteIdentifierCharacter(character) {
                cursor += 1
                continue
            }
            guard character == colonUnit, cursor + 1 < length, text.character(at: cursor + 1) == colonUnit else { break }
            cursor += 2
        }
        return cursor
    }

    /// Whether the prefix at `offset` is a `$` inside a word SQLite is already reading. `$` is one of its identifier
    /// characters; `@`, `:` and `#` are not, and always start a token.
    ///
    /// A byte order mark is white space where a token could start and an identifier character inside a word, and `?1`
    /// ends at its last digit, so a `$` after either one starts a token. Measured on 3.46.
    private static func continuesSQLiteWord(_ text: NSString, at offset: Int) -> Bool {
        guard text.character(at: offset) == SqlDollarQuote.dollar else { return false }
        var cursor = offset
        while cursor > 0, text.character(at: cursor - 1) == byteOrderMark {
            cursor -= 1
        }
        guard cursor > 0, isSQLiteIdentifierCharacter(text.character(at: cursor - 1)) else { return false }
        while cursor > 0, isDigit(text.character(at: cursor - 1)) {
            cursor -= 1
        }
        return cursor == 0 || text.character(at: cursor - 1) != questionMark
    }

    private static let byteOrderMark: UInt16 = 0xFEFF
    private static let questionMark = UInt16(UnicodeScalar("?").value)
    private static let capitalM = UInt16(UnicodeScalar("M").value)
    private static let digitZero = UInt16(UnicodeScalar("0").value)
    private static let digitNine = UInt16(UnicodeScalar("9").value)
    private static let colonUnit = UInt16(UnicodeScalar(":").value)
    private static let parameterPrefixes: Set<UInt16> = [
        SqlDollarQuote.dollar,
        UInt16(UnicodeScalar("@").value),
        UInt16(UnicodeScalar(":").value),
        UInt16(UnicodeScalar("#").value),
    ]

    private static func isDigit(_ character: UInt16) -> Bool {
        character >= digitZero && character <= digitNine
    }

    /// SQLite's `IdChar`: ASCII letters, digits, `_`, `$`, and every unit from 0x80 up.
    private static func isSQLiteIdentifierCharacter(_ character: UInt16) -> Bool {
        SqlDollarQuote.isIdentifierPart(character) || character == SqlDollarQuote.dollar || character >= 0x80
    }

    /// SQLite's `sqlite3Isspace`: a space and U+0009 to U+000D, and no other control character.
    private static func isSQLiteSpace(_ character: UInt16) -> Bool {
        character == space || (character >= tab && character <= carriageReturn)
    }
}
