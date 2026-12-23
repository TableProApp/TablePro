import Foundation

// Which sql_variant base types hold a text whole. SQL Server's own conversions take more than that without an error: an
// empty text as the int 0, 5 as the bit 1, 1,5 as the money 15, 16777217 as the real 16777216, a timestamp without its
// offset, and 23:59:59.999 as the datetime of the next day's midnight.
struct MSSQLVariantText {
    enum Shape: Equatable {
        case number(Number)
        case date
        case dateTime(Clock)
        case dateTimeOffset(Clock)
        case time(Clock)
        case uniqueIdentifier
        case other
    }

    struct Number: Equatable {
        var integerDigits = 0
        var fractionDigits = 0
        var isWhole = true
        var hasExponent = false
    }

    struct Clock: Equatable {
        var fractionDigits = 0
        // A datetime counts in steps that end in 0, 3 or 7 milliseconds.
        var isDatetimeStep = true
        var isWholeMinute = true
    }

    let text: String
    let shape: Shape

    init(_ text: String) {
        self.text = text
        shape = Self.number(in: text).map(Shape.number)
            ?? Self.moment(in: text)
            ?? (Self.isUniqueIdentifier(text) ? .uniqueIdentifier : .other)
    }

    // The types a plain cast takes the text into, with no length, precision or scale of their own.
    var fixedTypes: [String] {
        switch shape {
        case .number(let number):
            var types = approximateTypes
            if !number.hasExponent, number.fractionDigits <= 4 { types += moneyTypes }
            if number.isWhole { types += integerTypes }
            if isBit { types.append("bit") }
            return types
        case .date:
            return ["date"]
        case .uniqueIdentifier:
            return ["uniqueidentifier"]
        case .dateTime, .dateTimeOffset, .time, .other:
            return isBit ? ["bit"] : []
        }
    }

    // A datetime and a smalldatetime read `yyyy-mm-dd` by the login's language unless a style says which it is.
    var languageReadTypes: [String] {
        switch shape {
        case .date:
            return ["datetime", "smalldatetime"]
        case .dateTime(let clock):
            guard clock.isDatetimeStep else { return [] }
            return clock.isWholeMinute ? ["datetime", "smalldatetime"] : ["datetime"]
        case .number, .dateTimeOffset, .time, .uniqueIdentifier, .other:
            return []
        }
    }

    // The start of the text up to its last fraction digit that counts. A datetime takes three fraction digits and refuses
    // more, zeros included.
    var withoutFractionZeros: String {
        guard text.contains(".") else { return text }
        let trimmed = String(text.reversed().drop { $0 == "0" }.reversed())
        return trimmed.hasSuffix(".") ? String(trimmed.dropLast()) : trimmed
    }

    // The type that takes a scale of up to seven digits, and the digits this text needs.
    var scaledType: (name: String, fractionDigits: Int)? {
        switch shape {
        case .date: return ("datetime2", 0)
        case .dateTime(let clock): return ("datetime2", clock.fractionDigits)
        case .dateTimeOffset(let clock): return ("datetimeoffset", clock.fractionDigits)
        case .time(let clock): return ("time", clock.fractionDigits)
        case .number, .uniqueIdentifier, .other: return nil
        }
    }

    var decimal: Number? {
        guard case .number(let number) = shape, !number.hasExponent else { return nil }
        return number
    }

    var isASCII: Bool { text.utf8.allSatisfy { $0 < 0x80 } }

    private var isBit: Bool { ["0", "1", "true", "false"].contains(text.lowercased()) }

    private var integerTypes: [String] {
        var types: [String] = []
        if UInt8(text) != nil { types.append("tinyint") }
        if Int16(text) != nil { types.append("smallint") }
        if Int32(text) != nil { types.append("int") }
        if Int64(text) != nil { types.append("bigint") }
        return types
    }

    private var moneyTypes: [String] {
        guard let amount = Decimal(string: text, locale: Self.posix) else { return [] }
        // A bigint and an int of ten-thousandths.
        func holds(_ range: ClosedRange<Int64>) -> Bool {
            (Decimal(range.lowerBound)...Decimal(range.upperBound)).contains(amount * 10_000)
        }
        return (holds(Int64.min...Int64.max) ? ["money"] : [])
            + (holds(Int64(Int32.min)...Int64(Int32.max)) ? ["smallmoney"] : [])
    }

    // A float and a real hold few decimal texts exactly, so one is kept when it reads back as typed, to the digits typed.
    private var approximateTypes: [String] {
        let digits = Self.significantDigits(of: text)
        func readsBack(_ value: Double?) -> Bool {
            guard let value, value.isFinite, digits.count <= 17 else { return false }
            guard !digits.isEmpty else { return true }
            return Self.significantDigits(of: String(format: "%.*e", digits.count - 1, value)) == digits
        }
        return (readsBack(Double(text)) ? ["float"] : []) + (readsBack(Float(text).map(Double.init)) ? ["real"] : [])
    }

    private static let posix = Locale(identifier: "en_US_POSIX")

    // Without the sign, the point, the exponent and the leading zeros. The trailing ones count: 100000010 as a real is
    // 100000008.
    private static func significantDigits(of number: String) -> [UInt8] {
        let zero = UInt8(ascii: "0")
        let mantissa = number.utf8.prefix { $0 != UInt8(ascii: "e") && $0 != UInt8(ascii: "E") }
        return Array(mantissa.filter { (zero...UInt8(ascii: "9")).contains($0) }.drop { $0 == zero })
    }

    // `00123` and `+5` are codes a number would strip, so they stay text.
    private static func number(in text: String) -> Number? {
        var cursor = Cursor(text)
        var number = Number()
        _ = cursor.take("-")
        let whole = cursor.takeDigits()
        guard whole.count <= 1 || whole.first != UInt8(ascii: "0") else { return nil }
        number.integerDigits = whole.drop { $0 == UInt8(ascii: "0") }.count
        var hasDigits = !whole.isEmpty
        if cursor.take(".") {
            let fraction = cursor.takeDigits()
            guard !fraction.isEmpty else { return nil }
            hasDigits = true
            number.isWhole = false
            number.fractionDigits = significantFraction(fraction)
        }
        guard hasDigits else { return nil }
        if cursor.take("e") || cursor.take("E") {
            cursor.takeSign()
            guard !cursor.takeDigits().isEmpty else { return nil }
            number.isWhole = false
            number.hasExponent = true
        }
        return cursor.isAtEnd ? number : nil
    }

    private static func moment(in text: String) -> Shape? {
        var cursor = Cursor(text)
        if cursor.takeDate() {
            if cursor.isAtEnd { return .date }
            guard cursor.take(" ") || cursor.take("T"), let clock = clock(from: &cursor) else { return nil }
            if cursor.isAtEnd { return .dateTime(clock) }
            _ = cursor.take(" ")
            return cursor.takeOffset() && cursor.isAtEnd ? .dateTimeOffset(clock) : nil
        }
        cursor = Cursor(text)
        guard let clock = clock(from: &cursor), cursor.isAtEnd else { return nil }
        return .time(clock)
    }

    private static func clock(from cursor: inout Cursor) -> Clock? {
        guard (1...2).contains(cursor.takeDigits().count), cursor.take(":"), cursor.takeDigits().count == 2 else { return nil }
        var clock = Clock()
        guard cursor.take(":") else { return clock }
        let seconds = cursor.takeDigits()
        guard seconds.count == 2 else { return nil }
        clock.isWholeMinute = seconds.allSatisfy { $0 == UInt8(ascii: "0") }
        guard cursor.take(".") else { return clock }
        let fraction = cursor.takeDigits()
        clock.fractionDigits = significantFraction(fraction)
        clock.isDatetimeStep = clock.fractionDigits < 3
            || (clock.fractionDigits == 3 && "37".utf8.contains(fraction[fraction.startIndex + 2]))
        if clock.fractionDigits > 0 { clock.isWholeMinute = false }
        return (1...7).contains(fraction.count) ? clock : nil
    }

    private static func significantFraction(_ digits: ArraySlice<UInt8>) -> Int {
        (digits.lastIndex { $0 != UInt8(ascii: "0") }).map { $0 - digits.startIndex + 1 } ?? 0
    }

    private static func isUniqueIdentifier(_ text: String) -> Bool {
        let groups = text.utf8.split(separator: UInt8(ascii: "-"), omittingEmptySubsequences: false)
        return groups.map(\.count) == [8, 4, 4, 4, 12] && groups.allSatisfy { group in
            group.allSatisfy { Character(UnicodeScalar($0)).isHexDigit }
        }
    }

    private struct Cursor {
        private let bytes: [UInt8]
        private var position = 0

        init(_ text: String) {
            bytes = Array(text.utf8)
        }

        var isAtEnd: Bool { position == bytes.count }

        mutating func take(_ character: Unicode.Scalar) -> Bool {
            guard position < bytes.count, bytes[position] == UInt8(ascii: character) else { return false }
            position += 1
            return true
        }

        mutating func takeSign() {
            _ = take("-") || take("+")
        }

        mutating func takeDigits() -> ArraySlice<UInt8> {
            let start = position
            while position < bytes.count, (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(bytes[position]) { position += 1 }
            return bytes[start..<position]
        }

        mutating func takeDate() -> Bool {
            takeDigits().count == 4 && take("-") && takeDigits().count == 2 && take("-") && takeDigits().count == 2
        }

        mutating func takeOffset() -> Bool {
            if take("Z") { return true }
            guard take("-") || take("+") else { return false }
            return takeDigits().count == 2 && take(":") && takeDigits().count == 2
        }
    }
}
