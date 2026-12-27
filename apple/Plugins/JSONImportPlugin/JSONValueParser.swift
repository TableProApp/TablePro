//
//  JSONValueParser.swift
//  JSONImportPlugin
//

import Foundation
import TableProNumberFormatting

// `JSONSerialization`, except that a number it rounds, turns into zero or refuses comes back as a
// `NumberText.RawNumber` holding the digits of the file.
nonisolated enum JSONValueParser {
    // Far inside the 512 KB stack of a background thread.
    private static let maxDepth = 128

    static func parse(_ text: Data) throws -> Any {
        // Text that is broken or nested too deep for the walk goes to `JSONSerialization` as well.
        guard mayHoldLongNumber(text), let value = try? walk(text) else { return try parsed(text) }
        return value
    }

    // A double keeps any 15 digits, an `Int64` any 18, and an exponent of two digits stays in a
    // double's range. Digits inside a string count too, which only costs time.
    private static func mayHoldLongNumber(_ text: Data) -> Bool {
        text.withUnsafeBytes { bytes in
            var digits = 0
            var limit = 18
            for byte in bytes {
                switch byte {
                case 0x30...0x39:
                    digits += 1
                    if digits > limit { return true }
                case 0x2E:
                    if digits > 15 { return true }
                    limit = 15
                case 0x45, 0x65:
                    if digits > 15 { return true }
                    limit = digits > 0 ? 2 : 18
                    digits = 0
                case 0x2B, 0x2D:
                    guard limit != 2 || digits > 0 else { continue }
                    digits = 0
                    limit = 18
                default:
                    digits = 0
                    limit = 18
                }
            }
            return false
        }
    }

    private static func walk(_ text: Data) throws -> Any {
        var reader = JSONDocumentReader(text: text)
        try reader.startDocument()
        let value = try value(in: &reader, depth: 0)
        try reader.expectEnd()
        return value
    }

    private static func value(in reader: inout JSONDocumentReader, depth: Int) throws -> Any {
        guard let first = try reader.nextSignificantByte(), depth < maxDepth else { throw JSONDocumentError.endsEarly }
        switch first {
        case JSONDocumentReader.openBrace:
            let object = NSMutableDictionary()
            guard try reader.enterObject() else { return object }
            repeat {
                let name = try reader.memberName()
                let member = try value(in: &reader, depth: depth + 1)
                // A parsed object keeps the first of two members that share a name.
                if object[name] == nil { object[name] = member }
            } while try reader.continueObject()
            return object
        case JSONDocumentReader.openBracket:
            let array = NSMutableArray()
            guard try reader.enterArray() else { return array }
            repeat {
                array.add(try value(in: &reader, depth: depth + 1))
            } while try reader.continueArray()
            return array
        case JSONDocumentReader.quote:
            return try reader.readString()
        case 0x2D, 0x30...0x39:
            return try number(reader.readValue())
        default:
            return try parsed(reader.readValue())
        }
    }

    private static func number(_ text: Data) throws -> Any {
        guard mayHoldLongNumber(text) else { return try parsed(text) }
        if let number = try? parsed(text) as? NSNumber, keepsDigits(number, of: text) { return number }
        guard let digits = String(bytes: text, encoding: .utf8), let raw = NumberText.RawNumber(digits) else {
            return try parsed(text)
        }
        return raw
    }

    // A decimal is kept only for a whole number such as `5.00000000000000000`, which an integer column takes as `5`.
    private static func keepsDigits(_ number: NSNumber, of text: Data) -> Bool {
        let stored = NumberText.text(for: number)
        guard !(number is NSDecimalNumber) || Int64(stored) != nil else { return false }
        return significantDigits(stored.utf8) == significantDigits(text)
    }

    private static func significantDigits(_ number: some Sequence<UInt8>) -> ArraySlice<UInt8> {
        var digits = number.prefix { $0 != 0x45 && $0 != 0x65 }.filter { (0x30...0x39).contains($0) }.drop { $0 == 0x30 }
        while digits.last == 0x30 { digits.removeLast() }
        return digits
    }

    private static func parsed(_ text: Data) throws -> Any {
        try JSONSerialization.jsonObject(with: text, options: .fragmentsAllowed)
    }
}
