//
//  JSONFieldSurvey.swift
//  JSONImportPlugin
//

import Foundation
import TableProPluginKit

/// Every field any row of the file names, each with the first value it holds and a type that fits
/// every value it holds. It keeps one small record per field rather than the values themselves,
/// so it can read every row of a file of any size.
nonisolated struct JSONFieldSurvey {
    private var profiles: [String: JSONFieldProfile] = [:]

    mutating func add(_ row: NSDictionary) {
        row.enumerateKeysAndObjects { key, value, _ in
            guard let name = key as? String else { return }
            add(value, named: name)
        }
    }

    /// Reads numeric values from the object's raw UTF-8 text so numbers that `JSONSerialization`
    /// widens to unsigned 64-bit, rounds past 38 decimal digits, or underflows to zero are judged
    /// by the digits the file actually wrote.
    mutating func add(_ row: NSDictionary, rawBytes: Data) {
        let scanned = JSONRawObjectScanner.forEachMember(in: rawBytes) { name, bytes, range in
            guard !range.isEmpty else { return }
            let first = bytes[range.lowerBound]
            if first == 0x6E {
                // Keep the column registered even when every row holds null.
                if profiles[name] == nil {
                    profiles[name] = JSONFieldProfile()
                }
                return
            }
            if JSONRawObjectScanner.isNumberStart(first) {
                let rawText = JSONRawObjectScanner.utf8String(bytes, range)
                let kind = JSONValueKind(numberText: rawText)
                profiles[name, default: JSONFieldProfile()].add(kind: kind) {
                    if kind == .other {
                        return String(rawText.prefix(80))
                    }
                    if let parsed = row[name] {
                        return JSONImportParsing.sampleString(parsed)
                    }
                    return String(rawText.prefix(80))
                }
                return
            }
            if let parsed = row[name] {
                profiles[name, default: JSONFieldProfile()].add(parsed)
            }
        }
        if !scanned {
            add(row)
        }
    }

    mutating func add(_ value: Any, named name: String) {
        profiles[name, default: JSONFieldProfile()].add(value)
    }

    mutating func add(_ value: Any, rawBytes: Data, named name: String) {
        if let rawText = JSONRawObjectScanner.rawNumberText(in: rawBytes) {
            let kind = JSONValueKind(numberText: rawText)
            profiles[name, default: JSONFieldProfile()].add(kind: kind) {
                kind == .other ? String(rawText.prefix(80)) : JSONImportParsing.sampleString(value)
            }
            return
        }
        add(value, named: name)
    }

    var fields: [PluginImportField] {
        profiles.keys.sorted().map { name in
            let profile = profiles[name] ?? JSONFieldProfile()
            return PluginImportField(
                name: name,
                sampleValue: profile.sampleValue,
                inferredType: profile.kinds.inferredType
            )
        }
    }
}

nonisolated struct JSONFieldProfile {
    private(set) var sampleValue: String?
    private(set) var kinds = JSONValueKinds()

    mutating func add(_ value: Any) {
        let kind = JSONValueKind(of: value)
        guard kind != .null else { return }
        if sampleValue == nil {
            sampleValue = JSONImportParsing.sampleString(value)
        }
        kinds.add(kind)
    }

    mutating func add(kind: JSONValueKind, sample: () -> String) {
        guard kind != .null else { return }
        if sampleValue == nil {
            sampleValue = sample()
        }
        kinds.add(kind)
    }
}

nonisolated struct JSONValueKinds {
    private var sawValue = false
    private var allNested = true
    private var allBoolean = true
    private var allInteger = true
    private var allDouble = true

    mutating func add(_ kind: JSONValueKind) {
        sawValue = true
        if kind != .nested { allNested = false }
        if kind != .boolean { allBoolean = false }
        if kind != .integer, kind != .integerOnly { allInteger = false }
        if kind != .integer, kind != .real { allDouble = false }
    }

    var inferredType: PluginImportFieldType {
        guard sawValue else { return .text }
        if allNested { return .json }
        if allBoolean { return .boolean }
        if allInteger { return .integer }
        if allDouble { return .real }
        return .text
    }
}

/// Classifies a JSON value for column type inference. Whole numbers that fit signed 64-bit stay
/// integers, and split on whether they also survive `Double` so mixing `9007199254740993` with
/// `1.5` falls back to text instead of rounding in a real column.
nonisolated enum JSONValueKind: Equatable {
    case null
    case nested
    case boolean
    case integer
    case integerOnly
    case real
    case other

    private static let maxExactDoubleSignificantDigits = 767

    init(of value: Any) {
        let object = value as AnyObject
        switch CFGetTypeID(object) {
        case CFNullGetTypeID():
            self = .null
        case CFArrayGetTypeID(), CFDictionaryGetTypeID():
            self = .nested
        case CFBooleanGetTypeID():
            self = .boolean
        case CFNumberGetTypeID():
            guard let number = object as? NSNumber else {
                self = .other
                return
            }
            if number is NSDecimalNumber {
                self.init(numberText: number.stringValue)
                return
            }
            if CFNumberIsFloatType(number) {
                self = number.doubleValue.isFinite ? .real : .other
                return
            }
            // `JSONSerialization` stores unsigned 64-bit values past `Int64.max` with objCType `Q`.
            if number.objCType.pointee == 0x51, number.uint64Value > UInt64(Int64.max) {
                self = .other
                return
            }
            let integer = number.int64Value
            self = Int64(exactly: Double(integer)) == integer ? .integer : .integerOnly
        default:
            self = .other
        }
    }

    init(numberText text: String) {
        let unsigned = text.first == "-" ? text.dropFirst() : text[...]
        let whole = unsigned.prefix(while: Self.isDigit)
        guard !whole.isEmpty else {
            self = .other
            return
        }
        if whole.count == unsigned.count {
            guard let integer = Int64(text) else {
                self = .other
                return
            }
            self = Int64(exactly: Double(integer)) == integer ? .integer : .integerOnly
            return
        }
        self = Self.survivesDouble(text) ? .real : .other
    }

    // Whether a double still gives back every digit written, matching `CSVTypeInferrer`.
    static func survivesDouble(_ text: String) -> Bool {
        guard let number = Double(text) else { return false }
        let mantissa = text.prefix { $0 != "e" && $0 != "E" }.drop { $0 == "-" }
        guard mantissa.allSatisfy({ isDigit($0) || $0 == "." }) else { return false }
        let digits = significantDigits(mantissa)
        guard !digits.isEmpty else { return true }
        guard digits.count <= maxExactDoubleSignificantDigits, number.isFinite else { return false }
        let stored = String(format: "%.\(digits.count - 1)e", number.magnitude)
        return significantDigits(stored.prefix { $0 != "e" }) == digits
    }

    private static func significantDigits(_ mantissa: Substring) -> String {
        let digits = mantissa.filter(isDigit).drop { $0 == "0" }
        let trailingZeros = digits.reversed().prefix { $0 == "0" }.count
        return String(digits.dropLast(trailingZeros))
    }

    private static func isDigit(_ character: Character) -> Bool {
        ("0"..."9").contains(character)
    }
}

/// Scans the top-level members of a UTF-8 JSON object already validated by `JSONSerialization`.
/// Keeping the first member on duplicate keys matches `JSONSerialization` and `members(ofObjectAt:)`.
nonisolated enum JSONRawObjectScanner {
    private static let quote: UInt8 = 0x22
    private static let backslash: UInt8 = 0x5C
    private static let comma: UInt8 = 0x2C
    private static let colon: UInt8 = 0x3A
    private static let openBracket: UInt8 = 0x5B
    private static let closeBracket: UInt8 = 0x5D
    private static let openBrace: UInt8 = 0x7B
    private static let closeBrace: UInt8 = 0x7D

    static func isNumberStart(_ byte: UInt8) -> Bool {
        byte == 0x2D || (0x30...0x39).contains(byte)
    }

    static func utf8String(_ bytes: UnsafeBufferPointer<UInt8>, _ range: Range<Int>) -> String {
        String(decoding: UnsafeBufferPointer(rebasing: bytes[range]), as: UTF8.self)
    }

    static func rawNumberText(in data: Data) -> String? {
        data.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return nil }
            let bytes = UnsafeBufferPointer(start: base.assumingMemoryBound(to: UInt8.self), count: raw.count)
            var start = 0
            if bytes.count >= 3, bytes[0] == 0xEF, bytes[1] == 0xBB, bytes[2] == 0xBF {
                start = 3
            }
            while start < bytes.count, isWhitespace(bytes[start]) { start += 1 }
            guard start < bytes.count, isNumberStart(bytes[start]) else { return nil }
            var end = bytes.count
            while end > start, isWhitespace(bytes[end - 1]) { end -= 1 }
            return utf8String(bytes, start..<end)
        }
    }

    @discardableResult
    static func forEachMember(
        in data: Data,
        _ body: (_ name: String, _ bytes: UnsafeBufferPointer<UInt8>, _ range: Range<Int>) -> Void
    ) -> Bool {
        data.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return false }
            let bytes = UnsafeBufferPointer(start: base.assumingMemoryBound(to: UInt8.self), count: raw.count)
            var index = 0
            if bytes.count >= 3, bytes[0] == 0xEF, bytes[1] == 0xBB, bytes[2] == 0xBF {
                index = 3
            }
            skipWhitespace(bytes, &index)
            guard index < bytes.count, bytes[index] == openBrace else { return false }
            index += 1

            var seenNames: Set<String> = []
            while true {
                skipWhitespace(bytes, &index)
                guard index < bytes.count else { return true }
                if bytes[index] == closeBrace { return true }
                guard bytes[index] == quote else { return false }
                guard let name = readString(bytes, &index) else { return false }
                skipWhitespace(bytes, &index)
                guard index < bytes.count, bytes[index] == colon else { return false }
                index += 1
                skipWhitespace(bytes, &index)
                let valueStart = index
                guard skipValue(bytes, &index) else { return false }
                let valueEnd = index
                if seenNames.insert(name).inserted {
                    body(name, bytes, valueStart..<valueEnd)
                }
                skipWhitespace(bytes, &index)
                guard index < bytes.count else { return true }
                if bytes[index] == comma {
                    index += 1
                    continue
                }
                return bytes[index] == closeBrace
            }
        }
    }

    static func forEachRawNumber(in data: Data, _ body: (_ name: String, _ rawText: String) -> Void) {
        forEachMember(in: data) { name, bytes, range in
            guard !range.isEmpty, isNumberStart(bytes[range.lowerBound]) else { return }
            body(name, utf8String(bytes, range))
        }
    }

    private static func isWhitespace(_ byte: UInt8) -> Bool {
        byte == 0x20 || byte == 0x09 || byte == 0x0A || byte == 0x0D
    }

    private static func skipWhitespace(_ bytes: UnsafeBufferPointer<UInt8>, _ index: inout Int) {
        while index < bytes.count, isWhitespace(bytes[index]) {
            index += 1
        }
    }

    private static func readString(_ bytes: UnsafeBufferPointer<UInt8>, _ index: inout Int) -> String? {
        let start = index
        index += 1
        var hasEscape = false
        var escaped = false
        while index < bytes.count {
            let byte = bytes[index]
            if escaped {
                escaped = false
            } else if byte == backslash {
                hasEscape = true
                escaped = true
            } else if byte == quote {
                let contentEnd = index
                index += 1
                guard hasEscape else {
                    return utf8String(bytes, (start + 1)..<contentEnd)
                }
                let literal = Data(bytes[start..<index])
                return (try? JSONSerialization.jsonObject(with: literal, options: .fragmentsAllowed)) as? String
            }
            index += 1
        }
        return nil
    }

    private static func skipValue(_ bytes: UnsafeBufferPointer<UInt8>, _ index: inout Int) -> Bool {
        guard index < bytes.count else { return false }
        switch bytes[index] {
        case quote:
            return skipString(bytes, &index)
        case openBrace, openBracket:
            return skipContainer(bytes, &index)
        default:
            while index < bytes.count {
                let byte = bytes[index]
                if isWhitespace(byte) || byte == comma || byte == closeBrace || byte == closeBracket {
                    break
                }
                index += 1
            }
            return true
        }
    }

    private static func skipString(_ bytes: UnsafeBufferPointer<UInt8>, _ index: inout Int) -> Bool {
        index += 1
        var escaped = false
        while index < bytes.count {
            let byte = bytes[index]
            index += 1
            if escaped {
                escaped = false
            } else if byte == backslash {
                escaped = true
            } else if byte == quote {
                return true
            }
        }
        return false
    }

    private static func skipContainer(_ bytes: UnsafeBufferPointer<UInt8>, _ index: inout Int) -> Bool {
        var depth = 0
        var inString = false
        var escaped = false
        while index < bytes.count {
            let byte = bytes[index]
            index += 1
            if inString {
                if escaped {
                    escaped = false
                } else if byte == backslash {
                    escaped = true
                } else if byte == quote {
                    inString = false
                }
                continue
            }
            switch byte {
            case quote:
                inString = true
            case openBrace, openBracket:
                depth += 1
            case closeBrace, closeBracket:
                depth -= 1
                if depth == 0 { return true }
            default:
                break
            }
        }
        return false
    }
}
