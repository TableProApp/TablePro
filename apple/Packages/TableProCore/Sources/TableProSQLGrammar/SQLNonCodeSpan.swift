import Foundation

/// The one lexer: where a comment, a literal or a quoted identifier that starts at an offset ends, read by an engine's
/// ``SQLLexicalGrammar``.
///
/// Everything that has to know where code stops asks here: the statement scanner, the folding scanner, the token
/// cursor, the row-limit detector, the code-only projection the classifiers read, and the diagnostics. Two readers
/// that disagree about where a string ends can disagree about where a statement ends, and the gate that tiers one
/// statement would then let the engine run two.
public enum SQLNonCodeSpan {
    public enum Kind: Sendable, Equatable {
        case lineComment
        case blockComment

        /// MySQL's `/*! ... */`, whose body the server runs. It is code to a reader of statements, and one opaque
        /// token to a reader of boundaries.
        case executableComment

        /// A string, a dollar-quoted body, or a quoted identifier: one token nothing inside can end early.
        case quoted

        /// SQLite's `$name(...)` parameter, which swallows quotes and semicolons up to its `)`.
        case parameter

        public var isComment: Bool {
            self == .lineComment || self == .blockComment
        }
    }

    public struct Span: Sendable, Equatable {
        public let kind: Kind
        public let start: Int

        /// Past the closing delimiter, or the end of the text when the span never closes.
        public let end: Int

        /// Where the body stops, before the closing delimiter.
        public let contentEnd: Int

        /// Line feeds inside the span. A line comment ends at its line feed and does not count it.
        public let newlines: Int

        /// False when the text ended before the span's closing delimiter, so everything after its start is inside it.
        public let isTerminated: Bool

        public init(kind: Kind, start: Int, end: Int, contentEnd: Int, newlines: Int, isTerminated: Bool) {
            self.kind = kind
            self.start = start
            self.end = end
            self.contentEnd = contentEnd
            self.newlines = newlines
            self.isTerminated = isTerminated
        }
    }

    private static let openBracket = UInt16(UnicodeScalar("[").value)
    private static let closeBracket = UInt16(UnicodeScalar("]").value)
    private static let capitalE = UInt16(UnicodeScalar("E").value)
    private static let smallE = UInt16(UnicodeScalar("e").value)
    private static let smallB = UInt16(UnicodeScalar("b").value)
    private static let at = UInt16(UnicodeScalar("@").value)
    private static let colon = UInt16(UnicodeScalar(":").value)

    /// The comment, literal or quoted identifier starting at `index`, or nil when `index` starts code.
    public static func span(at index: Int, in text: NSString, grammar: SQLLexicalGrammar) -> Span? {
        let length = text.length
        guard index >= 0, index < length else { return nil }
        let character = text.character(at: index)

        if let comment = commentSpan(at: index, character: character, in: text, length: length, grammar: grammar) {
            return comment
        }
        if grammar.isQuote(character) {
            return quotedSpan(at: index, quote: character, in: text, length: length, grammar: grammar)
        }
        if grammar.contains(.curlyQuotes),
           character == SqlLexer.openCurlySingleQuote || character == SqlLexer.openCurlyDoubleQuote {
            return closedSpan(.quoted, at: index, SqlLexer.skipCurlyQuoted(text, from: index, length: length), closerLength: 1)
        }
        if grammar.contains(.bracketQuotedIdentifiers), character == openBracket {
            let span = SqlLexer.skipBracketedIdentifier(
                text,
                from: index,
                length: length,
                doubledCloseEscapes: grammar.contains(.doubledClosingBracketEscapes)
            )
            return closedSpan(.quoted, at: index, span, closerLength: 1)
        }
        if grammar.contains(.angleQuotedIdentifiers), character == SqlLexer.openAngleQuote {
            let span = SqlLexer.skipAngleQuotedIdentifier(
                text,
                from: index,
                length: length,
                backslashEscapes: grammar.contains(.backslashEscapesInAngleQuotes)
            )
            return closedSpan(.quoted, at: index, span, closerLength: 1)
        }
        if let prefixed = prefixedLiteralSpan(at: index, character: character, in: text, length: length, grammar: grammar) {
            return prefixed
        }
        if character == SqlDollarQuote.dollar, let dollar = dollarQuotedSpan(at: index, in: text, grammar: grammar) {
            return dollar
        }
        guard grammar.contains(.parenthesizedParameterNames),
              let parameter = SqlLexer.skipParenthesizedParameterName(text, at: index, length: length)
        else {
            return nil
        }
        return Span(
            kind: .parameter,
            start: index,
            end: parameter.next,
            contentEnd: parameter.next,
            newlines: 0,
            isTerminated: parameter.isClosed
        )
    }

    /// Where the span starting at `index` ends, or nil when `index` starts code. An executable comment is code, so it
    /// answers nil: the reader walks into it and reads its body.
    public static func end(at index: Int, in text: NSString, grammar: SQLLexicalGrammar) -> Int? {
        guard let span = span(at: index, in: text, grammar: grammar), span.kind != .executableComment else {
            return nil
        }
        return span.end
    }

    // A reader that walks every unit asks this first, and `span(at:)` only where the answer can be a span.
    public static func mayStart(_ unit: UInt16) -> Bool {
        switch unit {
        case SqlLexer.dash, SqlLexer.hash, SqlLexer.slash, SqlLexer.singleQuote, SqlLexer.doubleQuote, SqlLexer.backtick,
             openBracket, SqlLexer.openAngleQuote, SqlDollarQuote.dollar, at, colon, capitalE, smallE, smallB,
             SqlLexer.smallQ, SqlLexer.capitalQ, SqlLexer.smallN, SqlLexer.capitalN, SqlLexer.openCurlySingleQuote,
             SqlLexer.openCurlyDoubleQuote, SqlLexer.wideDash, SqlLexer.wideSlash:
            return true
        default:
            return false
        }
    }

    // Units past a span's start that decide its kind (`nq'` and a delimiter outside the BMP), and past its end that
    // decide where it ends (a doubled quote or `]]` after the closer).
    private static let openerLookahead = 8
    private static let closerLookahead = 1

    // Whether text appended after `text` could change what `span(at: index)` answered, which a chunked reader waits on.
    public static func needsMoreText(_ span: Span?, at index: Int, in text: NSString, grammar: SQLLexicalGrammar) -> Bool {
        let length = text.length
        guard length - index > openerLookahead else { return true }
        guard let span else { return opensPastTheEnd(at: index, in: text, grammar: grammar) }
        if !span.isTerminated || span.end + closerLookahead > length {
            return true
        }
        guard grammar.contains(.escapeStringContinuations), span.kind == .quoted,
              [capitalE, smallE, smallB].contains(text.character(at: span.start)),
              case .runsOut = continuation(after: span.end, in: text, length: length, grammar: grammar)
        else {
            return false
        }
        return true
    }

    // A dollar tag or a Tcl-style parameter name can run past any fixed lookahead before it shows what it opens.
    private static func opensPastTheEnd(at index: Int, in text: NSString, grammar: SQLLexicalGrammar) -> Bool {
        let length = text.length
        if grammar.contains(.heredocDollarQuotes), text.character(at: index) == SqlDollarQuote.dollar {
            return ClickHouseHeredoc.mayOpen(at: index, in: text, anyTag: grammar.contains(.heredocTagsTakeAnyText))
        }
        if let style = grammar.dollarQuoteStyle, text.character(at: index) == SqlDollarQuote.dollar,
           case .needsMoreData = SqlDollarQuote.scanOpener(
               at: index,
               in: text,
               bufLen: length,
               style: style,
               continuesName: { SQLNonCodeSpan.continuesName(beforeDollar: $0, grammar: grammar) }
           ) {
            return true
        }
        guard grammar.contains(.parenthesizedParameterNames) else { return false }
        return SqlLexer.parameterNameEnd(text, at: index, length: length) == length
    }

    public static func isWordUnit(_ unit: UInt16) -> Bool {
        if unit < 0x80 {
            return SqlDollarQuote.isIdentifierPart(unit)
        }
        return !SQLSeparatingCharacter.isSeparating(unit)
    }

    /// Whether a literal prefix right after `unit` is part of the name `unit` belongs to, so `x$e'\'` is the name
    /// `x$e` and a plain string. PostgreSQL 17.11 continues a name with `$` and every unit from 0x80 up, and DuckDB
    /// 1.5.4 and 2.0.0 do too, less the spaces they blank (measured). CockroachDB's scanner reads bytes the same way, and
    /// KingbaseES, a PostgreSQL fork, is taken to. Oracle and Dameng document `$` and `#` as name characters, and run
    /// one statement per call.
    public static func continuesName(beforePrefix unit: UInt16, grammar: SQLLexicalGrammar) -> Bool {
        if grammar.contains(.symbolsAndControlsInNames), isControlNameUnit(unit) {
            return true
        }
        if unit >= 0x80 {
            return !endsNameAsBlank(unit, grammar: grammar)
        }
        return SqlDollarQuote.isIdentifierPart(unit) || unit == SqlDollarQuote.dollar
            || (unit == SqlLexer.hash && grammar.contains(.dollarAndHashInIdentifiers))
    }

    /// Whether a `$` right after `unit` is part of the name `unit` belongs to, as in `a$$b`, rather than a dollar
    /// quote's opener. On DuckDB `SELECT` + U+200B + `$$...$$` opens one, measured on 2.0.0.
    public static func continuesName(beforeDollar unit: UInt16, grammar: SQLLexicalGrammar) -> Bool {
        if grammar.contains(.symbolsAndControlsInNames), isControlNameUnit(unit) {
            return true
        }
        return SqlDollarQuote.isIdentifierContinuation(unit) && !endsNameAsBlank(unit, grammar: grammar)
    }

    // A unit that continues a name only where the grammar has `.symbolsAndControlsInNames`, as DuckDB 2.0 reads one:
    // an ASCII control other than a blank or NUL, and any unit from 0x80 up but a space DuckDB blanks first.
    static func continuesNameAsSymbolOrControl(_ unit: UInt16, grammar: SQLLexicalGrammar) -> Bool {
        guard grammar.contains(.symbolsAndControlsInNames) else { return false }
        return isControlNameUnit(unit) || (unit >= 0x80 && !endsNameAsBlank(unit, grammar: grammar))
    }

    // Whether a text holding `unit` can read differently under `.symbolsAndControlsInNames`.
    static func isControlOrSymbolNameUnit(_ unit: UInt16) -> Bool {
        if unit < 0x80 { return isControlNameUnit(unit) }
        guard let scalar = UnicodeScalar(unit) else { return true }
        return !scalar.properties.isAlphabetic
    }

    private static func isControlNameUnit(_ unit: UInt16) -> Bool {
        (0x01...0x08).contains(unit) || (0x0E...0x1F).contains(unit) || unit == 0x7F
    }

    private static func endsNameAsBlank(_ unit: UInt16, grammar: SQLLexicalGrammar) -> Bool {
        grammar.contains(.nonASCIISpacesEndNames) && spacesBeforeLexing.contains(unit)
    }

    // MARK: - Comments

    private static func commentSpan(
        at index: Int,
        character: UInt16,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> Span? {
        if startsLineComment(at: index, character: character, in: text, length: length, grammar: grammar) {
            let end = SqlLexer.endOfLineComment(
                text,
                from: index,
                length: length,
                carriageReturnEnds: grammar.contains(.carriageReturnEndsLineComments),
                formFeedEnds: grammar.contains(.formFeedEndsLineComments),
                unicodeLineBreaksEnd: grammar.contains(.unicodeLineBreaksEndLineComments)
            )
            return Span(kind: .lineComment, start: index, end: end, contentEnd: end, newlines: 0, isTerminated: true)
        }
        if grammar.contains(.wideCommentOpeners), SqlLexer.startsWideBlockComment(text, at: index, length: length) {
            let comment = plainBlockComment(at: index, in: text, length: length, grammar: grammar)
            return closedSpan(.blockComment, at: index, comment, closerLength: 2)
        }
        guard SqlLexer.startsBlockComment(text, at: index, length: length) else { return nil }
        if grammar.contains(.executableComments),
           let opener = SqlLexer.executableCommentOpenerLength(text, at: index, length: length) {
            return executableCommentSpan(at: index, openerLength: opener, in: text, length: length, grammar: grammar)
        }
        let comment = plainBlockComment(at: index, in: text, length: length, grammar: grammar)
        return closedSpan(.blockComment, at: index, comment, closerLength: 2)
    }

    private static func plainBlockComment(
        at index: Int,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> SqlLexer.Span {
        grammar.contains(.nestedBlockComments)
            ? SqlLexer.skipNestedBlockComment(text, from: index, length: length)
            : SqlLexer.skipBlockComment(text, from: index, length: length)
    }

    // The server lexes a run body as code, comments included, and a nested opener opens no second level: the first
    // `*/` read as code closes the comment. Measured on MySQL 8.0 and 8.4 and MariaDB 10.11 and 11.4.
    private static func executableCommentSpan(
        at index: Int,
        openerLength: Int,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> Span {
        var cursor = index + openerLength
        var newlines = 0
        while cursor < length {
            let character = text.character(at: cursor)
            if character == SqlLexer.star, cursor + 1 < length, text.character(at: cursor + 1) == SqlLexer.slash {
                return Span(
                    kind: .executableComment,
                    start: index,
                    end: cursor + 2,
                    contentEnd: cursor,
                    newlines: newlines,
                    isTerminated: true
                )
            }
            if SqlLexer.startsBlockComment(text, at: cursor, length: length) {
                if let nested = SqlLexer.executableCommentOpenerLength(text, at: cursor, length: length) {
                    cursor += nested
                    continue
                }
                let comment = plainBlockComment(at: cursor, in: text, length: length, grammar: grammar)
                newlines += comment.newlines
                cursor = comment.next
                continue
            }
            if let inner = span(at: cursor, in: text, grammar: grammar) {
                newlines += inner.newlines
                cursor = max(inner.end, cursor + 1)
                continue
            }
            if character == SqlLexer.newline {
                newlines += 1
            }
            cursor += 1
        }
        return Span(
            kind: .executableComment,
            start: index,
            end: length,
            contentEnd: length,
            newlines: newlines,
            isTerminated: false
        )
    }

    private static let emptyExponentFacts: SQLLexicalGrammar = [
        .pointedExponentSignsNeedNoDigits, .emptyExponentsEndInOneCharacterTokens,
    ]

    private static func startsLineComment(
        at index: Int,
        character: UInt16,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> Bool {
        if character == SqlLexer.dash {
            guard !grammar.contains(.withoutDashComments), SqlLexer.startsDashComment(
                text,
                at: index,
                length: length,
                needsWhitespace: grammar.contains(.dashCommentsNeedWhitespace)
            ) else { return false }
            if grammar.contains(.exponentSignsNeedNoDigits), TSQLTokens.signsExponent(at: index, in: text, grammar: grammar) {
                return false
            }
            guard !grammar.isDisjoint(with: emptyExponentFacts) else { return true }
            switch MySQLEmptyExponent.part(at: index, in: text) {
            case .sign: return !grammar.contains(.pointedExponentSignsNeedNoDigits)
            case .following: return !grammar.contains(.emptyExponentsEndInOneCharacterTokens)
            case nil: return true
            }
        }
        if character == SqlLexer.hash {
            return grammar.contains(.hashLineComments)
        }
        if character == SqlLexer.wideDash {
            return grammar.contains(.wideCommentOpeners) && SqlLexer.startsWideLineComment(text, at: index, length: length)
        }
        guard character == SqlLexer.slash, grammar.contains(.doubleSlashLineComments) else { return false }
        return SqlLexer.startsDoubleSlash(text, at: index, length: length)
    }

    // MARK: - Literals

    private static func quotedSpan(
        at index: Int,
        quote: UInt16,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> Span {
        let backslashEscapes = grammar.backslashEscapes(inQuote: quote)
        if grammar.contains(.tripleQuotedStrings), SqlLexer.startsTripleQuote(text, at: index, length: length) {
            let span = SqlLexer.skipTripleQuotedString(
                text,
                from: index,
                length: length,
                backslashEscapes: backslashEscapes
            )
            return closedSpan(.quoted, at: index, span, closerLength: 3)
        }
        let span = SqlLexer.skipQuotedString(
            text,
            from: index,
            quote: quote,
            length: length,
            backslashEscapes: backslashEscapes
        )
        return closedSpan(.quoted, at: index, span, closerLength: 1)
    }

    /// `E'...'`, `b'...'` and `q'[...]'`, which only start where a name does not go on: `xE'` and `x$E'` are a name
    /// followed by a string.
    private static func prefixedLiteralSpan(
        at index: Int,
        character: UInt16,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> Span? {
        guard index == 0 || !continuesName(beforePrefix: text.character(at: index - 1), grammar: grammar) else {
            return nil
        }
        let startsEscapeString = grammar.contains(.escapeStringPrefix) && (character == capitalE || character == smallE)
        let startsEscapeBytes = grammar.contains(.escapeBytesPrefix) && character == smallB
        if startsEscapeString || startsEscapeBytes,
           index + 1 < length,
           text.character(at: index + 1) == SqlLexer.singleQuote {
            var span = SqlLexer.skipQuotedString(
                text,
                from: index + 1,
                quote: SqlLexer.singleQuote,
                length: length,
                backslashEscapes: true
            )
            if grammar.contains(.escapeStringContinuations) {
                var newlines = span.newlines
                while span.isClosed,
                      case .quote(let continued) = continuation(after: span.next, in: text, length: length, grammar: grammar) {
                    span = SqlLexer.skipQuotedString(
                        text,
                        from: continued.quote,
                        quote: SqlLexer.singleQuote,
                        length: length,
                        backslashEscapes: true
                    )
                    newlines += continued.newlines + span.newlines
                }
                span = SqlLexer.Span(next: span.next, newlines: newlines, isClosed: span.isClosed)
            }
            return closedSpan(.quoted, at: index, span, closerLength: 1)
        }
        guard grammar.contains(.alternativeQuoting),
              let literal = SqlLexer.skipAlternativeQuotedString(text, at: index, length: length)
        else {
            return nil
        }
        return Span(
            kind: .quoted,
            start: index,
            end: literal.span.next,
            contentEnd: literal.bodyEnd,
            newlines: literal.span.newlines,
            isTerminated: literal.span.isClosed
        )
    }


    // DuckDB turns these into spaces before it lexes, outside what its pre-lexing pass reads as a quote, and no other
    // non-ASCII unit (measured on 1.5.4 and 2.0.0). PostgreSQL and CockroachDB read them as part of a name.
    static let spacesBeforeLexing: Set<UInt16> = Set([0x00A0, 0x202F, 0x205F, 0x2060, 0x3000, 0xFEFF])
        .union(0x2000...0x200B)

    /// The quote that carries on the string closed just before `index`, as PostgreSQL's `quotecontinue` finds it: only
    /// blanks and `--` comments between, a line break among them. PostgreSQL 16 and later take a vertical tab for a
    /// blank; an older server refuses the text. A non-ASCII space is a blank only where DuckDB 1.5 has blanked it
    /// first: PostgreSQL 17.11 reads `E'a'` + U+00A0 + line break + `'b'` as a name between two strings.
    private enum Continuation {
        case quote((quote: Int, newlines: Int))
        case none
        // Only blanks and comments up to the end of the text, so more text could still carry the string on.
        case runsOut
    }

    private static func continuation(
        after index: Int,
        in text: NSString,
        length: Int,
        grammar: SQLLexicalGrammar
    ) -> Continuation {
        var cursor = index
        var lineBroke = false
        var newlines = 0
        while cursor < length {
            switch text.character(at: cursor) {
            case SqlLexer.newline:
                lineBroke = true
                newlines += 1
                cursor += 1
            case SqlLexer.carriageReturn:
                lineBroke = true
                cursor += 1
            case SqlLexer.space, SqlLexer.tab, SqlLexer.verticalTab, SqlLexer.formFeed:
                cursor += 1
            case let unit where endsNameAsBlank(unit, grammar: grammar):
                cursor += 1
            case SqlLexer.dash where SqlLexer.startsLineComment(text, at: cursor, length: length):
                cursor = SqlLexer.endOfLineComment(
                    text,
                    from: cursor,
                    length: length,
                    carriageReturnEnds: true,
                    formFeedEnds: false
                )
            case SqlLexer.dash where cursor + 1 == length:
                return .runsOut
            case SqlLexer.singleQuote where lineBroke:
                return .quote((cursor, newlines))
            default:
                return .none
            }
        }
        return .runsOut
    }

    private static func dollarQuotedSpan(at index: Int, in text: NSString, grammar: SQLLexicalGrammar) -> Span? {
        if grammar.contains(.heredocDollarQuotes) {
            return ClickHouseHeredoc.span(at: index, in: text, anyTag: grammar.contains(.heredocTagsTakeAnyText))
        }
        let length = text.length
        guard let style = grammar.dollarQuoteStyle,
              case .opener(let openerLength, let tag) = SqlDollarQuote.scanOpener(
                  at: index,
                  in: text,
                  bufLen: length,
                  style: style,
                  continuesName: { SQLNonCodeSpan.continuesName(beforeDollar: $0, grammar: grammar) }
              )
        else {
            return nil
        }
        let body = SqlLexer.skipDollarQuotedBody(text, from: index + openerLength, tag: tag, length: length)
        return Span(
            kind: .quoted,
            start: index,
            end: body.span.next,
            contentEnd: body.bodyEnd,
            newlines: body.span.newlines,
            isTerminated: body.span.isClosed
        )
    }

    /// A span whose closer is `closerLength` units long. One that ran to the end of the text without a closer runs its
    /// content to the end of the text.
    private static func closedSpan(_ kind: Kind, at start: Int, _ span: SqlLexer.Span, closerLength: Int) -> Span {
        Span(
            kind: kind,
            start: start,
            end: span.next,
            contentEnd: span.isClosed ? max(start, span.next - closerLength) : span.next,
            newlines: span.newlines,
            isTerminated: span.isClosed
        )
    }
}
