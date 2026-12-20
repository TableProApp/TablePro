import Foundation

// The text DuckDB's lexer gets under a reading with `.nonASCIISpacesEndNames`. `Parser::StripUnicodeSpaces` swaps a
// non-ASCII space for a blank only while it thinks it is outside a quote, and its quotes are its own: `'`, `"`, a
// dollar quote and a `--` comment, with no backslash escape, backtick name or block comment. So a blanked space can sit
// beside a kept one, which is a name character to the lexer: in `LIKE` + U+00A0 + `E'\''` the space is blanked and the
// pass then holds a quote open to the next `'`. Ported from DuckDB 2.0.0 (`src/parser/parser.cpp`, the same in 1.5.0)
// with its loop bounds, as the Linux app's `unicode_spaces.rs` is.
enum DuckDBUnicodeSpaces {
    // Each text sent to DuckDB gets a pass of its own from its start: the whole text, and each statement `execution`
    // cuts from it. Empty when `grammar` blanks no space or the pass blanks none.
    static func lexings(of text: String, grammar: SQLLexicalGrammar, execution: SQLLexicalGrammar) -> [SQLLexing] {
        guard grammar.contains(.nonASCIISpacesEndNames), holdsSpace(text) else { return [] }
        let sent = [text] + SQLStatementScanner.executableStatements(in: text, grammar: execution).map(\.sql)
        // A space the pass leaves is one DuckDB's lexer reads as part of a name.
        let kept = grammar.subtracting(.nonASCIISpacesEndNames)
        var seen: Set<String> = []
        return sent.compactMap { blanked($0) }
            .filter { seen.insert($0).inserted }
            .map { SQLLexing(grammar: kept, text: $0) }
    }

    // Nil when the pass blanks nothing. Every listed space is one UTF-16 unit and becomes one blank, so offsets agree.
    static func blanked(_ text: String) -> String? {
        let query = Array(text.utf8)
        let spaces = blankedSpaces(in: query)
        guard !spaces.isEmpty else { return nil }
        var output: [UInt8] = []
        output.reserveCapacity(query.count)
        var previous = 0
        for space in spaces {
            output.append(contentsOf: query[previous..<space.lowerBound])
            output.append(blank)
            previous = space.upperBound
        }
        output.append(contentsOf: query[previous...])
        return String(bytes: output, encoding: .utf8)
    }

    private static func holdsSpace(_ text: String) -> Bool {
        text.utf16.contains { $0 >= 0xA0 && SQLNonCodeSpan.spacesBeforeLexing.contains($0) }
    }

    private enum State {
        case regular
        case quoted(UInt8)
        case dollarQuoted(tag: Range<Int>)
        case lineComment
    }

    private static let blank = UInt8(ascii: " ")
    private static let dollar = UInt8(ascii: "$")
    private static let dash = UInt8(ascii: "-")
    private static let singleQuote = UInt8(ascii: "'")
    private static let doubleQuote = UInt8(ascii: "\"")
    private static let lineFeed = UInt8(ascii: "\n")
    private static let carriageReturn = UInt8(ascii: "\r")

    private static func blankedSpaces(in query: [UInt8]) -> [Range<Int>] {
        let size = query.count
        var spaces: [Range<Int>] = []
        var state = State.regular
        var position = 0
        scan: while true {
            switch state {
            case .regular:
                while position + 2 < size {
                    let byte = query[position]
                    if let length = spaceLength(at: position, in: query) {
                        spaces.append(position..<(position + length))
                    } else if byte == singleQuote || byte == doubleQuote {
                        position += 1
                        state = .quoted(byte)
                        continue scan
                    } else if byte == dollar, query[position + 1] == dollar || startsTag(query[position + 1]) {
                        position += 1
                        let start = position
                        while position + 2 < size {
                            if query[position] == dollar {
                                state = .dollarQuoted(tag: start..<position)
                                continue scan
                            }
                            // No quote opened, so the pass reads this byte again as code.
                            guard continuesTag(query[position]) else { continue scan }
                            position += 1
                        }
                        break scan
                    } else if byte == dash, query[position + 1] == dash {
                        state = .lineComment
                        continue scan
                    }
                    position += 1
                }
                break scan
            case .quoted(let quote):
                while position + 1 < size {
                    guard query[position] == quote else {
                        position += 1
                        continue
                    }
                    if query[position + 1] == quote {
                        position += 2
                        continue
                    }
                    position += 1
                    state = .regular
                    continue scan
                }
                break scan
            case .dollarQuoted(let tag):
                // The closer is looked for from the opener's last `$`, so `$$$` closes at once, and the pass goes on
                // at the closer's last `$`, where the next dollar quote may open.
                while position + 2 < size {
                    let closer = position + tag.count + 1
                    if query[position] == dollar, closer < size, query[closer] == dollar,
                       query[(position + 1)..<closer].elementsEqual(query[tag]) {
                        position = closer
                        state = .regular
                        continue scan
                    }
                    position += 1
                }
                break scan
            case .lineComment:
                while position < size {
                    if query[position] == lineFeed || query[position] == carriageReturn {
                        state = .regular
                        continue scan
                    }
                    position += 1
                }
                break scan
            }
        }
        return spaces
    }

    // `SQLNonCodeSpan.spacesBeforeLexing` in UTF-8. The caller sees that two bytes follow `position`.
    private static func spaceLength(at position: Int, in query: [UInt8]) -> Int? {
        let second = query[position + 1]
        let third = query[position + 2]
        switch query[position] {
        case 0xC2:
            return second == 0xA0 ? 2 : nil
        case 0xE2:
            if second == 0x80 { return (0x80...0x8B).contains(third) || third == 0xAF ? 3 : nil }
            return second == 0x81 && (third == 0x9F || third == 0xA0) ? 3 : nil
        case 0xE3:
            return second == 0x80 && third == 0x80 ? 3 : nil
        case 0xEF:
            return second == 0xBB && third == 0xBF ? 3 : nil
        default:
            return nil
        }
    }

    private static func startsTag(_ byte: UInt8) -> Bool {
        (UInt8(ascii: "A")...UInt8(ascii: "Z")).contains(byte) || (UInt8(ascii: "a")...UInt8(ascii: "z")).contains(byte)
            || byte == UInt8(ascii: "_") || byte >= 0x80
    }

    private static func continuesTag(_ byte: UInt8) -> Bool {
        startsTag(byte) || (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(byte)
    }
}
