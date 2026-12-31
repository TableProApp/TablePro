//
//  ClickHouseCellValue.swift
//  ClickHouseDriverPlugin
//

import Foundation

// The server casts text to a column's type without an error where the value does not fit: 300 becomes 44 in a UInt8,
// 2024-02-30 becomes March 1 in a Date. The text is read here first. Text no rule here reads is left to the server.
nonisolated enum ClickHouseCellValue {
    struct Misfit: Error, Equatable {
        let value: String
        let typeName: String
    }

    indirect enum Item {
        case text(String)
        case null
        case list([Item])
    }

    static func item(_ text: String, of type: ClickHouseCellType) -> Item? {
        switch type.kind {
        case .array, .tuple:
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
        case .date(let range): fitsMoment(text, range: range, fractionDigits: 0)
        case .moment(let range, let digits): fitsMoment(text, range: range, fractionDigits: digits)
        case .duration(let digits): fitsDuration(text, fractionDigits: digits)
        case .array, .tuple, .other: true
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

    private static func fitsMoment(_ text: String, range: ClosedRange<String>, fractionDigits: Int) -> Bool {
        let parts = text.split(maxSplits: 1) { $0 == " " || $0 == "T" }
        let fields = (parts.first ?? "").split(separator: "-", omittingEmptySubsequences: false)
        guard fields.count == 3, fields[0].count == 4, fields.allSatisfy({ $0.count <= 4 && isDigits($0) }),
              let year = Int(fields[0]), let month = Int(fields[1]), let day = Int(fields[2]) else { return true }
        guard (1...12).contains(month), (1...daysInMonth(month, of: year)).contains(day),
              range.contains(String(format: "%04d-%02d-%02d", year, month, day)) else { return false }
        guard parts.count > 1 else { return true }
        return fitsClock(parts[1], hours: 0...23, fractionDigits: fractionDigits)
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
            case .tuple(let fields):
                return list(from: "(", to: ")") { $0 < fields.count ? fields[$0] : nil }
            default:
                return take("'") ? string() : word()
            }
        }

        private mutating func list(
            from open: Unicode.Scalar,
            to close: Unicode.Scalar,
            type: (Int) -> ClickHouseCellType?
        ) -> Item? {
            guard take(open) else { return nil }
            var items: [Item] = []
            skipSpace()
            if take(close) { return .list(items) }
            while let element = type(items.count), let next = item(of: element) {
                items.append(next)
                skipSpace()
                if take(close) { return .list(items) }
                guard take(",") else { return nil }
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
            let word = rest.prefix { !",)] \t\r\n".unicodeScalars.contains($0) }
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
