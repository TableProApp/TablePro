//
//  ClickHouseCellType.swift
//  ClickHouseDriverPlugin
//

import Foundation

nonisolated struct ClickHouseCellType {
    indirect enum Kind {
        case integer(limit: String, signed: Bool)
        case decimal(precision: Int, scale: Int)
        case float(isDouble: Bool)
        case brainFloat
        case date(ClosedRange<String>)
        case moment(Moment)
        case duration(fractionDigits: Int)
        case uuid
        case array(ClickHouseCellType)
        case map(ClickHouseCellType, ClickHouseCellType)
        case tuple([ClickHouseCellType])
        case variant([ClickHouseCellType])
        case dynamic
        case other
    }

    struct Moment {
        let days: ClosedRange<String>
        let fractionDigits: Int
        // A DateTime, which holds the seconds since 1970 that fit 32 bits.
        var isSeconds = false
        var zone: TimeZone?
    }

    // As the table has it, and without the wrappers.
    let declared: String
    let name: String
    let isNullable: Bool
    let kind: Kind
    let insertsTypesInMaps: Bool

    init(_ declared: String, server: ClickHouseServerVersion?) {
        var name = declared.trimmingCharacters(in: .whitespaces)
        var isNullable = false
        while let (wrapper, arguments) = Self.call(name), let inner = arguments.last {
            guard ["Nullable", "LowCardinality", "SimpleAggregateFunction"].contains(wrapper) else { break }
            isNullable = isNullable || wrapper == "Nullable"
            name = inner
        }
        self.declared = declared
        self.name = name
        self.isNullable = isNullable
        kind = Self.kind(of: name, server: server)
        insertsTypesInMaps = server?.isAtLeast(major: 26, minor: 8) ?? true
    }

    // In a list. A Variant and a Dynamic hold NULL without a Nullable.
    var takesNull: Bool {
        switch kind {
        case .variant, .dynamic: true
        default: isNullable
        }
    }

    // Its values may be lists, which the type does not tell.
    var isOpen: Bool {
        switch kind {
        case .variant, .dynamic, .other: true
        default: false
        }
    }

    var holdsFloats: Bool {
        switch kind {
        case .float: true
        case .array(let element): element.holdsFloats
        case .tuple(let fields): !fields.isEmpty && fields.allSatisfy(\.holdsFloats)
        default: false
        }
    }

    // A Variant or a Dynamic, whose type the server picks from the text.
    var holdsGuessedTypes: Bool {
        switch kind {
        case .variant, .dynamic: true
        case .array(let element): element.holdsGuessedTypes
        case .map(let key, let value): key.holdsGuessedTypes || value.holdsGuessedTypes
        case .tuple(let fields): fields.contains(where: \.holdsGuessedTypes)
        default: false
        }
    }

    // The server's own reader of free text, and never by a setting as its casts are.
    var bestEffortCall: String {
        let isPrecise = name.hasPrefix("DateTime64")
        let arguments = Self.call(name)?.arguments ?? (isPrecise ? ["3"] : [])
        return "parseDateTime\(isPrecise ? "64" : "")BestEffort(\((["?"] + arguments).joined(separator: ", ")))"
    }

    // The first value past the range, by the bits that hold its magnitude.
    private static let powersOfTwo = [
        7: "128", 8: "256", 15: "32768", 16: "65536", 31: "2147483648", 32: "4294967296",
        63: "9223372036854775808", 64: "18446744073709551616",
        127: "170141183460469231731687303715884105728", 128: "340282366920938463463374607431768211456",
        255: "57896044618658097711785492504343953926634992332820282019728792003956564819968",
        256: "115792089237316195423570985008687907853269984665640564039457584007913129639936"
    ]

    private static func kind(of name: String, server: ClickHouseServerVersion?) -> Kind {
        func inner(_ name: String) -> ClickHouseCellType { ClickHouseCellType(name, server: server) }
        // Measured on 26.3 and 26.8: the older one moves a date past its range to the end of it.
        func years(widenedIn release: Int, from first: String) -> ClosedRange<String> {
            let isWide = server?.isAtLeast(major: 26, minor: release) ?? true
            return isWide ? first..."9999-12-31" : "1900-01-01"..."2299-12-31"
        }
        let (base, arguments) = call(name) ?? (name, [])
        let numbers = arguments.compactMap { Int($0) }
        switch base {
        case "Decimal":
            return numbers.isEmpty ? .other : .decimal(precision: numbers[0], scale: numbers.count > 1 ? numbers[1] : 0)
        case "Float64": return .float(isDouble: true)
        case "Float32": return .float(isDouble: false)
        case "BFloat16": return .brainFloat
        case "Date": return .date("1970-01-01"..."2149-06-06")
        case "Date32": return .date(years(widenedIn: 8, from: "0000-01-01"))
        case "DateTime":
            // The days both ends fall on in any zone.
            return .moment(Moment(
                days: "1969-12-31"..."2106-02-07",
                fractionDigits: 0,
                isSeconds: true,
                zone: arguments.first.flatMap { TimeZone(identifier: $0.trimmingCharacters(in: ["'"])) }
            ))
        // The year 0 is stored as 1970 or as this year (measured on 26.8).
        case "DateTime64":
            return .moment(Moment(days: years(widenedIn: 7, from: "0001-01-01"), fractionDigits: numbers.first ?? 3))
        case "Time": return .duration(fractionDigits: 0)
        case "Time64": return .duration(fractionDigits: numbers.first ?? 3)
        case "UUID": return .uuid
        case "Array": return arguments.first.map { .array(inner($0)) } ?? .other
        case "Map": return arguments.count == 2 ? .map(inner(arguments[0]), inner(arguments[1])) : .other
        case "Tuple": return .tuple(arguments.map { inner(withoutFieldName($0)) })
        case "Variant": return .variant(arguments.map(inner))
        case "Dynamic": return .dynamic
        case "Nested": return .array(inner("Tuple(\(arguments.joined(separator: ", ")))"))
        case "Point": return .tuple([inner("Float64"), inner("Float64")])
        case "Ring", "LineString": return .array(inner("Point"))
        case "Polygon", "MultiLineString": return .array(inner("Ring"))
        case "MultiPolygon": return .array(inner("Polygon"))
        default: break
        }
        for (prefix, signed) in [("UInt", false), ("Int", true)] where base.hasPrefix(prefix) {
            guard let bits = Int(base.dropFirst(prefix.count)), let limit = powersOfTwo[signed ? bits - 1 : bits] else { break }
            return .integer(limit: limit, signed: signed)
        }
        return .other
    }

    // `Tuple(a UInt8)` and `Tuple(UInt8)` hold the same type.
    private static func withoutFieldName(_ element: String) -> String {
        let words = split(element, at: " ")
        return words.count > 1 ? words.dropFirst().joined(separator: " ") : element
    }

    private static func call(_ name: String) -> (base: String, arguments: [String])? {
        guard name.hasSuffix(")"), let open = name.firstIndex(of: "("), open > name.startIndex else { return nil }
        let inside = name[name.index(after: open)..<name.index(before: name.endIndex)]
        let arguments = split(String(inside), at: ",").map { $0.trimmingCharacters(in: .whitespaces) }
        return (String(name[..<open]), arguments)
    }

    // Outside brackets and quotes.
    private static func split(_ text: String, at separator: Character) -> [String] {
        var parts = [""]
        var depth = 0
        var quote: Character?
        var isEscaped = false
        for character in text {
            if let open = quote {
                if isEscaped {
                    isEscaped = false
                } else if character == "\\" {
                    isEscaped = true
                } else if character == open {
                    quote = nil
                }
            } else if character == "'" || character == "`" {
                quote = character
            } else if character == "(" {
                depth += 1
            } else if character == ")" {
                depth -= 1
            } else if character == separator, depth == 0 {
                parts.append("")
                continue
            }
            parts[parts.count - 1].append(character)
        }
        return parts
    }
}
