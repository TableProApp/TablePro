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
        // In a list with the range it is written at, quotes included.
        case text(String, at: Range<String.Index>? = nil)
        // A list in a Variant or a Dynamic, which the server prints without quotes.
        case open(String, at: Range<String.Index>? = nil)
        case null
        case list([Item])
    }

    // The times to put into the text, and what the values of its open types need.
    private struct Found {
        let source: String
        let isInVariant: Bool
        var times: [(text: String, at: Range<String.Index>?)] = []
        var open = ClickHouseOpenValue()

        func isWord(_ range: Range<String.Index>?) -> Bool {
            range.map { source[$0].first != "'" } ?? false
        }

        mutating func add(_ time: String, at range: Range<String.Index>?, isList: Bool = false) {
            times.append((range == nil || isList ? time : "'\(time)'", range))
        }
    }

    // The texts in quotes in a list whose types are not known.
    static func quoted(in text: String) -> [String] {
        text.matches(of: #/'(?:[^'\\]|\\.)*'/#).compactMap {
            var reader = Reader(String($0.output))
            guard case .text(let text, _) = reader.quoted() else { return nil }
            return text
        }
    }

    static func item(_ text: String, of type: ClickHouseCellType) -> Item? {
        switch type.kind {
        case .array, .tuple, .map:
            var reader = Reader(text)
            return reader.whole(of: type)
        case .variant where text.first.map("[({".contains) == true:
            return .open(text)
        default:
            return .text(text)
        }
    }

    // The text to send for `item`, read from `text`: a date or a time in the form every server reads the same way, and
    // all else as written.
    static func sent(
        _ text: String,
        as item: Item,
        of type: ClickHouseCellType,
        isInVariant: Bool = false
    ) throws(Misfit) -> (text: String, isBestEffort: Bool, readAs: String?) {
        if case .text(let value, _) = item, case .moment(let moment) = type.kind {
            let trimmed = value.trimmingCharacters(in: .whitespaces)
            switch ClickHouseTimeText(trimmed, in: moment) {
            case .canonical(let time): return (time, false, nil)
            case .bestEffort(let time): return (time, true, nil)
            case nil: throw Misfit(value: trimmed, typeName: type.name)
            }
        }
        var found = Found(source: text, isInVariant: isInVariant)
        try check(item, of: type, &found)
        let readAs = try found.open.readAs(type)
        switch item {
        case .text, .open: return (found.times.first?.text ?? text, false, readAs)
        case .null, .list: break
        }
        var sent = ""
        var end = text.startIndex
        for case (let time, let range?) in found.times {
            sent += text[end..<range.lowerBound] + time
            end = range.upperBound
        }
        return (sent + text[end...], false, readAs)
    }

    private static func check(
        _ item: Item,
        of type: ClickHouseCellType,
        _ found: inout Found
    ) throws(Misfit) {
        switch (item, type.kind) {
        case (.null, _):
            guard type.takesNull else { throw Misfit(value: "NULL", typeName: type.name) }
        case (.list(let items), .array(let element)):
            for item in items { try check(item, of: element, &found) }
        case (.list(let items), .tuple(let fields)):
            for (item, field) in zip(items, fields) { try check(item, of: field, &found) }
        case (.list(let items), .map(let key, let value)):
            for (index, item) in items.enumerated() {
                try check(item, of: index.isMultiple(of: 2) ? key : value, &found)
            }
        case (.text(let text, let range), .variant(let types)):
            let time = try found.open.addVariant(text, isList: false, isWord: found.isWord(range), type, types)
            if let time { found.add(time, at: range) }
        case (.open(let text, let range), .variant(let types)):
            let list = try found.open.addVariant(text, isList: true, isWord: false, type, types)
            if let list { found.add(list, at: range, isList: true) }
        // A Dynamic column of its own is cast from a String, which keeps its text.
        case (.text(let text, let range?), .dynamic):
            found.open.addDynamic(text, isList: false, isWord: found.isWord(range), type)
        case (.open(let text, _), .dynamic):
            found.open.addDynamic(text, isList: true, isWord: false, type)
        case (.text(let text, let range), _):
            let trimmed = text.trimmingCharacters(in: .whitespaces)
            if let time = found.isInVariant ? ClickHouseTimeText.printed(text, type) : time(trimmed, type.kind) {
                found.add(time, at: range)
            } else if !fits(trimmed, type.kind) {
                throw Misfit(value: trimmed, typeName: type.name)
            }
        case (.list, _), (.open, _):
            break
        }
    }

    private static func time(_ text: String, _ kind: ClickHouseCellType.Kind) -> String? {
        switch kind {
        case .date(let range): return ClickHouseTimeText.date(text, in: range)
        case .moment(let moment):
            guard case .canonical(let time) = ClickHouseTimeText(text, in: moment) else { return nil }
            return time
        default: return nil
        }
    }

    // In float notation: read as a whole number, -0 loses its sign and 1e23 makes an array empty.
    static func floatJSON(of item: Item, _ type: ClickHouseCellType) -> String? {
        switch (item, type.kind) {
        case (.null, .float):
            return "null"
        case (.text(let text, _), .float(let isDouble)):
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
        case .date, .moment: false
        case .duration(let digits): fitsDuration(text, fractionDigits: digits)
        case .uuid: fitsUUID(text)
        case .array, .tuple, .map, .variant, .dynamic, .other: true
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
        // The server reads `.`, `-` and `e5` as 0.
        guard !written.isEmpty else { return text.isEmpty }
        guard isDigits(written[...]), let exponent = halves.count > 1 ? Int(halves[1]) : 0 else { return true }
        let digits = written.drop { $0 == "0" }
        let significant = digits.reversed().drop { $0 == "0" }.count
        guard significant > 0 else { return true }
        guard abs(exponent) < 1_000 else { return false }
        let whole = parts[0].count - (written.count - digits.count) + exponent
        return whole <= precision - scale && significant - whole <= scale
    }

    private static func fitsFloat(_ text: String, isInfinite: Bool?) -> Bool {
        // Before 26.8 the server reads `.` as 0.
        signAndRest(of: text).rest != "." && (isInfinite != true || !text.contains(where: \.isNumber))
    }

    // 26.3 reads any 36 characters.
    private static func fitsUUID(_ text: String) -> Bool {
        let digits = text.filter { $0 != "-" }
        return digits.count != 32 || digits.allSatisfy(\.isHexDigit)
    }

    private static func fitsDuration(_ text: String, fractionDigits: Int) -> Bool {
        fitsClock(signAndRest(of: text).rest, hours: 0...999, fractionDigits: fractionDigits)
    }

    static func fitsClock(_ text: Substring, hours: ClosedRange<Int>, fractionDigits: Int) -> Bool {
        let halves = text.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        let fields = halves[0].split(separator: ":", omittingEmptySubsequences: false)
        let fraction = halves.count > 1 ? halves[1] : "0"
        guard (2...3).contains(fields.count), fields.allSatisfy({ $0.count <= 4 && isDigits($0) }), isDigits(fraction),
              let hour = Int(fields[0]) else { return true }
        return hours.contains(hour) && fields.dropFirst().allSatisfy { (Int($0) ?? 60) < 60 }
            && fraction.reversed().drop { $0 == "0" }.count <= fractionDigits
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

        mutating func quoted() -> Item? {
            take("'") ? string() : nil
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
                let start = rest.startIndex
                let isOpen = type.isOpen && rest.first.map("[({".unicodeScalars.contains) == true
                guard let item = isOpen ? nested() : take("'") ? string() : word() else { return nil }
                switch item {
                case .text(let text, _): return .text(text, at: start..<rest.startIndex)
                case .open(let text, _): return .open(text, at: start..<rest.startIndex)
                case .null, .list: return item
                }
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
                let next = separator(items.count)
                if next == ",", take(close) { return .list(items) }
                guard take(next) else { return nil }
                // The server takes one comma before the end: `[1,]`, `{'a':1,}`, and `(1,)` for a tuple of one.
                skipSpace()
                if next == ",", open != "(" || (items.count == 1 && type(1) == nil), take(close) { return .list(items) }
            }
            return nil
        }

        // What a Variant or a Dynamic holds may be a list of its own, which the server prints bare.
        private mutating func nested() -> Item? {
            var text = String.UnicodeScalarView()
            var open: [Unicode.Scalar] = []
            var quote: Unicode.Scalar?
            while let scalar = rest.popFirst() {
                text.append(scalar)
                switch scalar {
                case "\\":
                    guard let escaped = rest.popFirst() else { return nil }
                    text.append(escaped)
                case "'", "\"":
                    quote = quote == nil ? scalar : quote == scalar ? nil : quote
                case "[" where quote == nil: open.append("]")
                case "(" where quote == nil: open.append(")")
                case "{" where quote == nil: open.append("}")
                case "]" where quote == nil, ")" where quote == nil, "}" where quote == nil:
                    guard open.popLast() == scalar else { return nil }
                    if open.isEmpty { return .open(String(text)) }
                default:
                    break
                }
            }
            return nil
        }

        // As the server reads it: `'2024\/02\/30'` is a date too.
        private mutating func string() -> Item? {
            var text = String.UnicodeScalarView()
            while let scalar = rest.popFirst() {
                switch scalar {
                case "'":
                    guard take("'") else { return .text(String(text)) }
                    text.append(scalar)
                case "\\":
                    guard let escaped = rest.popFirst() else { return nil }
                    let code = escaped == "x" ? String(String.UnicodeScalarView(rest.prefix(2))) : ""
                    if let byte = UInt8(code, radix: 16), code.utf8.count == 2 {
                        rest.removeFirst(2)
                        text.append(UnicodeScalar(byte))
                    } else {
                        text.append(escaped == "0" ? "\0" : escaped)
                    }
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
