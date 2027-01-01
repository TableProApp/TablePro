//
//  ClickHouseCellValue.swift
//  ClickHouseDriverPlugin
//

import Foundation

// The server casts text to a column's type without an error where the value does not fit: 300 becomes 44 in a UInt8,
// 2024-02-30 becomes March 1 in a Date. Measured on 26.3 and 26.8. The text is read here first. Text no rule here reads is left to the server.
nonisolated enum ClickHouseCellValue {
    struct Misfit: Error, Equatable {
        let value: String
        let typeName: String

        var shownValue: String { String(value.prefix(100)) }
    }

    indirect enum Item {
        case text(String)
        case null
        case list([Item])
    }

    static func item(_ text: String, of type: ClickHouseCellType) -> Item? {
        switch type.kind {
        case .array, .tuple, .map:
            var reader = Reader(text)
            return reader.whole(of: type)
        default:
            return .text(text)
        }
    }

    static func misfit(in item: Item, of type: ClickHouseCellType) -> Misfit? {
        switch (item, type.kind) {
        case (.null, _):
            return type.isNullable ? nil : Misfit(value: "NULL", typeName: type.name)
        case (.list(let items), .array(let element)):
            return items.lazy.compactMap { misfit(in: $0, of: element) }.first
        case (.list(let items), .tuple(let fields)):
            return zip(items, fields).lazy.compactMap { misfit(in: $0, of: $1) }.first
        case (.list(let items), .map(let key, let value)):
            return items.enumerated().lazy.compactMap { misfit(in: $1, of: $0.isMultiple(of: 2) ? key : value) }.first
        case (.text(let text), _):
            let trimmed = text.trimmingCharacters(in: .whitespaces)
            return fits(trimmed, type.kind) ? nil : Misfit(value: trimmed, typeName: type.name)
        case (.list, _):
            return nil
        }
    }

    // In float notation: read as a whole number, -0 loses its sign and 1e23 makes an array empty.
    static func floatJSON(of item: Item, _ type: ClickHouseCellType) -> String? {
        switch (item, type.kind) {
        case (.null, .float):
            return "null"
        case (.text(let text), .float(let isDouble)):
            let trimmed = text.trimmingCharacters(in: .whitespaces)
            guard !trimmed.contains(where: { "xXpP(".contains($0) }),
                  let wide = Double(trimmed), let narrow = Float(trimmed) else { return nil }
            if wide.isNaN { return "\"nan\"" }
            if wide.isInfinite { return wide < 0 ? "\"-inf\"" : "\"inf\"" }
            return isDouble ? wide.description : narrow.description
        case (.list(let items), .array(let element)):
            let texts = items.compactMap { floatJSON(of: $0, element) }
            return texts.count == items.count ? "[\(texts.joined(separator: ","))]" : nil
        case (.list(let items), .tuple(let fields)) where items.count == fields.count:
            let texts = zip(items, fields).compactMap { floatJSON(of: $0, $1) }
            return texts.count == items.count ? "[\(texts.joined(separator: ","))]" : nil
        default:
            return nil
        }
    }

    // MARK: - One value

    private static func fits(_ text: String, _ kind: ClickHouseCellType.Kind) -> Bool {
        switch kind {
        case .integer(let limit, let signed): fitsInteger(text, limit: limit, signed: signed)
        case .decimal(let precision, let scale): fitsDecimal(text, precision: precision, scale: scale)
        case .float(let isDouble): fitsFloat(text, isInfinite: isDouble ? Double(text)?.isInfinite : Float(text)?.isInfinite)
        case .brainFloat: fitsFloat(text, isInfinite: Float(text)?.isInfinite)
        case .date(let range): fitsDate(text, range: range)
        case .moment(let moment): fitsMoment(text, moment)
        case .duration(let digits): fitsDuration(text, fractionDigits: digits)
        case .uuid: fitsUUID(text)
        case .array, .tuple, .map, .other: true
        }
    }

    private static func fitsInteger(_ text: String, limit: String, signed: Bool) -> Bool {
        let (isNegative, digits) = signAndRest(of: text)
        guard isDigits(digits) else { return true }
        let magnitude = digits.drop { $0 == "0" }
        guard !magnitude.isEmpty else { return true }
        if isNegative, !signed { return false }
        if magnitude.count != limit.count { return magnitude.count < limit.count }
        return isNegative ? magnitude <= limit : magnitude < limit
    }

    private static func fitsDecimal(_ text: String, precision: Int, scale: Int) -> Bool {
        let (_, unsigned) = signAndRest(of: text)
        let halves = unsigned.split(maxSplits: 1, omittingEmptySubsequences: false) { $0 == "e" || $0 == "E" }
        let parts = halves[0].split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        let written = parts.joined()
        guard isDigits(written[...]), let exponent = halves.count > 1 ? Int(halves[1]) : 0 else { return true }
        let digits = written.drop { $0 == "0" }
        let significant = digits.reversed().drop { $0 == "0" }.count
        guard significant > 0 else { return true }
        guard abs(exponent) < 1_000 else { return false }
        let whole = parts[0].count - (written.count - digits.count) + exponent
        return whole <= precision - scale && significant - whole <= scale
    }

    private static func fitsFloat(_ text: String, isInfinite: Bool?) -> Bool {
        isInfinite != true || !text.contains(where: \.isNumber)
    }

    private static func fitsDate(_ text: String, range: ClosedRange<String>) -> Bool {
        if text.count == 8, isDigits(text[...]) {
            return isDay(text.prefix(4), text.dropFirst(4).prefix(2), text.suffix(2), in: range) ?? true
        }
        let (day, time) = dayAndTime(of: text)
        return fitsDay(day, range: range) && !time.contains { ("1"..."9").contains($0) }
    }

    private static func fitsMoment(_ text: String, _ moment: ClickHouseCellType.Moment) -> Bool {
        if let fits = fitsNumber(text, moment) { return fits }
        let (day, written) = dayAndTime(of: text)
        let (time, offset) = clockAndOffset(of: written)
        guard let date = calendarDay(day) else { return true }
        // 26.8 stores 300000-01-01 as the year 3000.
        guard date[0].count <= 4 else { return false }
        guard isDay(date[0], date[1], date[2], in: moment.days) ?? true,
              time.isEmpty || fitsClock(time, hours: 0...23, fractionDigits: moment.fractionDigits) else { return false }
        return !moment.isSeconds || fitsSeconds(date, time, in: offset ?? moment.zone)
    }

    // A number is a time since 1970. Measured on 26.3 and 26.8. Nil where the digits are a date.
    private static func fitsNumber(_ text: String, _ moment: ClickHouseCellType.Moment) -> Bool? {
        let (isNegative, unsigned) = signAndRest(of: text)
        let halves = unsigned.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        guard let digits = halves.first, isDigits(digits), halves.count == 1 || isDigits(halves[1]) else { return nil }
        // 26.3 stores an earlier one as 1900-01-01.
        if isNegative { return digits.count < 10 || (digits.count == 10 && digits <= "2208988800") }
        switch digits.count {
        case 4 where halves.count == 1:
            return nil
        case 8, 14:
            guard halves.count == 1, moment.readsDigitsAsDate else { return false }
            return digits.count == 8 ? nil : fitsMoment("\(digits.prefix(8)) \(digits.suffix(6))", moment)
        case ...10:
            return !moment.isSeconds || digits.count < 10 || digits <= "4294967295"
        default:
            guard halves.count == 1 else { return false }
            // 26.3 counts these in the column's own fraction: 1700000000123 is right in a DateTime64(3) alone.
            guard moment.readsDigitsAsDate else { return moment.fractionDigits > 0 && digits.count == 10 + moment.fractionDigits }
            let finer = digits.dropFirst(10).reversed().drop { $0 == "0" }.count
            return [13, 16, 19].contains(digits.count) && finer <= moment.fractionDigits
                && (!moment.isSeconds || digits.prefix(10) <= "4294967295")
        }
    }

    // `2024-01-05`, `20240105`, `2024-01` and `2024`.
    private static func calendarDay(_ text: Substring) -> [Substring]? {
        if isDigits(text), text.count == 8 { return [text.prefix(4), text.dropFirst(4).prefix(2), text.suffix(2)] }
        let fields = text.split(omittingEmptySubsequences: false) { "-/.".contains($0) }
        guard fields.count <= 3, fields[0].count >= 4, isDigits(fields[0]) else { return nil }
        return fields + Array(repeating: "01", count: 3 - fields.count)
    }

    // `10:00:00`, `101010`, and either with `Z`, `+05`, `-0500` or `+05:00` after it.
    private static func clockAndOffset(of text: Substring) -> (clock: Substring, offset: TimeZone?) {
        var clock = text
        var offset: TimeZone?
        if text.last == "Z" {
            (clock, offset) = (text.dropLast(), .gmt)
        } else if let sign = text.lastIndex(where: { "+-".contains($0) }) {
            let digits = text[text.index(after: sign)...].filter { $0 != ":" }
            if [2, 4].contains(digits.count), let hours = Int(digits.prefix(2)), let minutes = Int("0" + digits.dropFirst(2)) {
                let seconds = (hours * 60 + minutes) * 60
                (clock, offset) = (text[..<sign], TimeZone(secondsFromGMT: text[sign] == "-" ? -seconds : seconds))
            }
        }
        guard clock.count == 6, isDigits(clock) else { return (clock, offset) }
        return ("\(clock.prefix(2)):\(clock.dropFirst(2).prefix(2)):\(clock.suffix(2))", offset)
    }

    // Only the days at the ends hold times on both sides of an end.
    private static func fitsSeconds(_ day: [Substring], _ time: Substring, in zone: TimeZone?) -> Bool {
        let date = day.compactMap { Int($0) }
        guard let zone, [[1_969, 12, 31], [1_970, 1, 1], [2_106, 2, 6], [2_106, 2, 7]].contains(date) else { return true }
        let fields = (time.split(separator: ".").first?.split(separator: ":").compactMap { Int($0) } ?? []) + [0, 0, 0]
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        let parts = DateComponents(
            year: date[0], month: date[1], day: date[2], hour: fields[0], minute: fields[1], second: fields[2]
        )
        guard let instant = calendar.date(from: parts) else { return true }
        return (0...Double(UInt32.max)).contains(instant.timeIntervalSince1970)
    }

    // The server reads a whole second as 1970 where its zone, west of UTC, is already in the next UTC year: 26.3 on
    // 2299-12-31, and a typed parameter on 9999-12-31 in 26.8. With a fraction it stores the time as written.
    static func withFraction(_ text: String) -> String {
        text.replacing(#/((?:2299|9999)-12-31[ T]\d\d:\d\d:\d\d)(?![\d.Z+\-])/#) { "\($0.1).0" }
    }

    private static func dayAndTime(of text: String) -> (day: Substring, time: Substring) {
        let parts = text.split(maxSplits: 1) { $0 == " " || $0 == "T" }
        return (parts.first ?? "", parts.count > 1 ? parts[1] : "")
    }

    private static func fitsDay(_ text: Substring, range: ClosedRange<String>) -> Bool {
        let fields = text.split(omittingEmptySubsequences: false) { "-/.".contains($0) }
        guard fields.count == 3, fields[0].count == 4 else { return true }
        return isDay(fields[0], fields[1], fields[2], in: range) ?? true
    }

    private static func isDay(
        _ year: Substring,
        _ month: Substring,
        _ day: Substring,
        in range: ClosedRange<String>
    ) -> Bool? {
        guard [year, month, day].allSatisfy({ $0.count <= 4 && isDigits($0) }),
              let year = Int(year), let month = Int(month), let day = Int(day) else { return nil }
        return (1...12).contains(month) && (1...daysInMonth(month, of: year)).contains(day)
            && range.contains(String(format: "%04d-%02d-%02d", year, month, day))
    }

    // 26.3 reads any 36 characters.
    private static func fitsUUID(_ text: String) -> Bool {
        let digits = text.filter { $0 != "-" }
        return digits.count != 32 || digits.allSatisfy(\.isHexDigit)
    }

    private static func fitsDuration(_ text: String, fractionDigits: Int) -> Bool {
        fitsClock(signAndRest(of: text).rest, hours: 0...999, fractionDigits: fractionDigits)
    }

    private static func fitsClock(_ text: Substring, hours: ClosedRange<Int>, fractionDigits: Int) -> Bool {
        let halves = text.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        let fields = halves[0].split(separator: ":", omittingEmptySubsequences: false)
        let fraction = halves.count > 1 ? halves[1] : "0"
        guard (2...3).contains(fields.count), fields.allSatisfy({ $0.count <= 4 && isDigits($0) }), isDigits(fraction),
              let hour = Int(fields[0]) else { return true }
        return hours.contains(hour) && fields.dropFirst().allSatisfy { (Int($0) ?? 60) < 60 }
            && fraction.reversed().drop { $0 == "0" }.count <= fractionDigits
    }

    private static func daysInMonth(_ month: Int, of year: Int) -> Int {
        switch month {
        case 2: (year.isMultiple(of: 4) && !year.isMultiple(of: 100)) || year.isMultiple(of: 400) ? 29 : 28
        case 4, 6, 9, 11: 30
        default: 31
        }
    }

    private static func signAndRest(of text: String) -> (isNegative: Bool, rest: Substring) {
        guard let first = text.first, first == "-" || first == "+" else { return (false, text[...]) }
        return (first == "-", text.dropFirst())
    }

    private static func isDigits(_ text: Substring) -> Bool {
        !text.isEmpty && text.utf8.allSatisfy { (0x30...0x39).contains($0) }
    }
}

nonisolated private extension ClickHouseCellValue {
    // `[1, 'a', NULL, (2, 'b')]`. Descends only as far as the type does.
    struct Reader {
        private var rest: Substring.UnicodeScalarView

        init(_ text: String) {
            rest = text[...].unicodeScalars
        }

        mutating func whole(of type: ClickHouseCellType) -> Item? {
            guard let item = item(of: type) else { return nil }
            skipSpace()
            return rest.isEmpty ? item : nil
        }

        private mutating func item(of type: ClickHouseCellType) -> Item? {
            skipSpace()
            switch type.kind {
            case .array(let element):
                return list(from: "[", to: "]") { _ in element }
            case .map(let key, let value):
                return list(from: "{", to: "}") { $0.isMultiple(of: 2) ? key : value } separator: { $0.isMultiple(of: 2) ? "," : ":" }
            case .tuple(let fields):
                return list(from: "(", to: ")") { $0 < fields.count ? fields[$0] : nil }
            default:
                return take("'") ? string() : word()
            }
        }

        private mutating func list(
            from open: Unicode.Scalar,
            to close: Unicode.Scalar,
            type: (Int) -> ClickHouseCellType?,
            separator: (Int) -> Unicode.Scalar = { _ in "," }
        ) -> Item? {
            guard take(open) else { return nil }
            var items: [Item] = []
            skipSpace()
            if take(close) { return .list(items) }
            while let element = type(items.count), let next = item(of: element) {
                items.append(next)
                skipSpace()
                if take(close) { return .list(items) }
                guard take(separator(items.count)) else { return nil }
            }
            return nil
        }

        // Only a number or a date is read further, and neither has an escape.
        private mutating func string() -> Item? {
            var text = String.UnicodeScalarView()
            while let scalar = rest.popFirst() {
                switch scalar {
                case "'":
                    guard take("'") else { return .text(String(text)) }
                    text.append(scalar)
                case "\\":
                    guard let escaped = rest.popFirst() else { return nil }
                    text.append(contentsOf: [scalar, escaped])
                default:
                    text.append(scalar)
                }
            }
            return nil
        }

        private mutating func word() -> Item? {
            let word = rest.prefix { !",:)]} \t\r\n".unicodeScalars.contains($0) }
            rest = rest[word.endIndex...]
            let text = String(word)
            guard !text.isEmpty else { return nil }
            return text.caseInsensitiveCompare("NULL") == .orderedSame ? .null : .text(text)
        }

        private mutating func skipSpace() {
            rest = rest.drop { $0.properties.isWhitespace }
        }

        private mutating func take(_ scalar: Unicode.Scalar) -> Bool {
            guard rest.first == scalar else { return false }
            rest.removeFirst()
            return true
        }
    }
}
