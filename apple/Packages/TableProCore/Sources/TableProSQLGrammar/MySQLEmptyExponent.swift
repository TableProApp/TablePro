import Foundation

// How MySQL and MariaDB read a `-` after the `e` of a number, from `sql/sql_lex.cc` (not measured). A number with a
// point, `1.`, `1.5` or `.5`, is read in `MY_LEX_REAL`, where an `e` takes the sign after it first and asks for a digit
// second; with no digit the number and its sign are dropped and the next character is a token by itself. So the first
// dash of `1.e-- 1` is the sign and the second a minus. A number with no point is read in `MY_LEX_NUMBER_IDENT`, which
// gives the sign back, so `1e-- 1` is a name and a comment.
enum MySQLEmptyExponent {
    enum Part {
        // The sign of an exponent with no digits.
        case sign

        // The character after such an exponent and its sign, a token whatever it is.
        case following
    }

    // Only reading forward tells a number's `e` from a name's: `1.e-` takes its sign, and `t.1.e-`, `@1.e-`, `0x1.e-`
    // and `1.e1.e-` leave it. So the names and numbers standing together before `index` are read from the first.
    static func part(at index: Int, in text: NSString) -> Part? {
        guard var cursor = runStart(before: index, in: text) else { return nil }
        // `\N` is NULL, and that token ends at its `N`.
        if cursor > 0, text.character(at: cursor - 1) == SqlLexer.backslash, text.character(at: cursor) == capitalN {
            cursor += 1
        }
        var scan = Scan(text: text, length: text.length, index: index, cursor: cursor)
        while scan.cursor < index, scan.part == nil {
            scan.readToken()
        }
        return scan.part
    }

    // Nil when the `-` at `index` follows neither an `e` nor an `e` and its sign, so no exponent can take it.
    static func runStart(before index: Int, in text: NSString) -> Int? {
        guard index > 0 else { return nil }
        let previous = text.character(at: index - 1)
        guard isExponentMark(previous)
            || (isSign(previous) && index > 1 && isExponentMark(text.character(at: index - 2)))
        else { return nil }
        var cursor = index
        while cursor > 0, continuesRun(text, at: cursor - 1) {
            cursor -= 1
        }
        return cursor
    }

    // A sign continues a run only after an `e`, so a run never reaches back over a `--`.
    private static func continuesRun(_ text: NSString, at index: Int) -> Bool {
        let unit = text.character(at: index)
        if isSign(unit) {
            return index > 0 && isExponentMark(text.character(at: index - 1))
        }
        return isNameUnit(unit) || unit == period || unit == at
    }

    private struct Scan {
        let text: NSString
        let length: Int
        let index: Int
        var cursor: Int
        var part: Part?

        // After a period the next token is a name even when it starts with a digit, as the `1e` of `t.1e`.
        private var nameFollows = false

        init(text: NSString, length: Int, index: Int, cursor: Int) {
            self.text = text
            self.length = length
            self.index = index
            self.cursor = cursor
        }

        mutating func readToken() {
            let unit = text.character(at: cursor)
            if nameFollows || (MySQLEmptyExponent.isNameUnit(unit) && !MySQLEmptyExponent.isDigit(unit)) {
                readName()
            } else if MySQLEmptyExponent.isDigit(unit) {
                readNumber()
            } else if unit == period {
                if hasDigit(at: cursor + 1) {
                    readReal(fractionAt: cursor + 1)
                } else {
                    readPeriod()
                }
            } else if unit == at {
                readVariable()
            } else {
                cursor += 1
            }
        }

        private func unit(at offset: Int) -> UInt16? {
            offset < length ? text.character(at: offset) : nil
        }

        private func hasDigit(at offset: Int) -> Bool {
            unit(at: offset).map(MySQLEmptyExponent.isDigit) ?? false
        }

        private func hasNameUnit(at offset: Int) -> Bool {
            unit(at: offset).map(MySQLEmptyExponent.isNameUnit) ?? false
        }

        private func end(from start: Int, while matches: (UInt16) -> Bool) -> Int {
            var end = start
            while let unit = unit(at: end), matches(unit) {
                end += 1
            }
            return end
        }

        // A name stops before a period, which joins it to the next name when a name character follows.
        private mutating func readName() {
            cursor = end(from: cursor, while: MySQLEmptyExponent.isNameUnit)
            nameFollows = false
            if unit(at: cursor) == period, hasNameUnit(at: cursor + 1) {
                readPeriod()
            }
        }

        private mutating func readPeriod() {
            cursor += 1
            nameFollows = hasNameUnit(at: cursor)
        }

        // `MY_LEX_NUMBER_IDENT`: `0x1F`, `0b11`, digits, or digits with an exponent that has its digits. Whatever
        // else runs on into a name character is a name from its first digit.
        private mutating func readNumber() {
            if text.character(at: cursor) == digitZero, let marker = unit(at: cursor + 1),
               marker == smallX || marker == smallB {
                let digits = end(from: cursor + 2, while: marker == smallX ? isHexDigit : isBinaryDigit)
                if digits > cursor + 2, !hasNameUnit(at: digits) {
                    cursor = digits
                } else {
                    readName()
                }
                return
            }
            let digits = end(from: cursor, while: MySQLEmptyExponent.isDigit)
            guard hasNameUnit(at: digits) else {
                if unit(at: digits) == period {
                    readReal(fractionAt: digits + 1)
                } else {
                    cursor = digits
                }
                return
            }
            if let mark = unit(at: digits), isExponentMark(mark) {
                let signed = unit(at: digits + 1).map(isSign) ?? false
                let exponent = digits + (signed ? 2 : 1)
                if hasDigit(at: exponent) {
                    cursor = end(from: exponent, while: MySQLEmptyExponent.isDigit)
                    return
                }
            }
            readName()
        }

        // `MY_LEX_REAL`, which starts after the point.
        private mutating func readReal(fractionAt fraction: Int) {
            let digits = end(from: fraction, while: MySQLEmptyExponent.isDigit)
            guard let mark = unit(at: digits), isExponentMark(mark) else {
                cursor = digits
                return
            }
            let signed = unit(at: digits + 1).map(isSign) ?? false
            let following = digits + (signed ? 2 : 1)
            if hasDigit(at: following) {
                cursor = end(from: following, while: MySQLEmptyExponent.isDigit)
                return
            }
            if signed, digits + 1 == index {
                part = .sign
            } else if following == index {
                part = .following
            }
            cursor = following + 1
        }

        // `@@` begins a system variable, read as names. Any other `@` runs on as a user variable or a host name does,
        // over ASCII letters, digits, `.`, `_` and `$`.
        private mutating func readVariable() {
            cursor += 1
            guard unit(at: cursor) == at else {
                cursor = end(from: cursor) { isHostNameUnit($0) }
                return
            }
            cursor = end(from: cursor + 1, while: MySQLEmptyExponent.isNameUnit)
            if unit(at: cursor) == period {
                readPeriod()
            }
        }
    }

    private static let period = UInt16(UnicodeScalar(".").value)
    private static let at = UInt16(UnicodeScalar("@").value)
    private static let plus = UInt16(UnicodeScalar("+").value)
    private static let digitZero = UInt16(UnicodeScalar("0").value)
    private static let digitOne = UInt16(UnicodeScalar("1").value)
    private static let digitNine = UInt16(UnicodeScalar("9").value)
    private static let smallB = UInt16(UnicodeScalar("b").value)
    private static let smallX = UInt16(UnicodeScalar("x").value)
    private static let smallE = UInt16(UnicodeScalar("e").value)
    private static let capitalE = UInt16(UnicodeScalar("E").value)
    private static let smallA = UInt16(UnicodeScalar("a").value)
    private static let smallF = UInt16(UnicodeScalar("f").value)
    private static let capitalA = UInt16(UnicodeScalar("A").value)
    private static let capitalF = UInt16(UnicodeScalar("F").value)
    private static let capitalN = SqlLexer.capitalN

    private static func isExponentMark(_ unit: UInt16) -> Bool {
        unit == smallE || unit == capitalE
    }

    private static func isSign(_ unit: UInt16) -> Bool {
        unit == plus || unit == SqlLexer.dash
    }

    private static func isDigit(_ unit: UInt16) -> Bool {
        unit >= digitZero && unit <= digitNine
    }

    private static func isBinaryDigit(_ unit: UInt16) -> Bool {
        unit == digitZero || unit == digitOne
    }

    private static func isHexDigit(_ unit: UInt16) -> Bool {
        isDigit(unit) || (unit >= smallA && unit <= smallF) || (unit >= capitalA && unit <= capitalF)
    }

    // The lexer's `ident_map`: ASCII letters, digits, `_`, `$`, and every multibyte character.
    private static func isNameUnit(_ unit: UInt16) -> Bool {
        SqlDollarQuote.isIdentifierContinuation(unit)
    }

    private static func isHostNameUnit(_ unit: UInt16) -> Bool {
        unit < 0x80 && (isNameUnit(unit) || unit == period)
    }
}
