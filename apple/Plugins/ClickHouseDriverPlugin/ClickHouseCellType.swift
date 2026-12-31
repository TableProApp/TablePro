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
        case moment(ClosedRange<String>, fractionDigits: Int)
        case duration(fractionDigits: Int)
        case array(ClickHouseCellType)
        case tuple([ClickHouseCellType])
        case other
    }

    let name: String
    let isNullable: Bool
    let kind: Kind

    init(_ declared: String) {
        var name = declared.trimmingCharacters(in: .whitespaces)
        var isNullable = false
        while let (wrapper, arguments) = Self.call(name), let inner = arguments.last {
            guard ["Nullable", "LowCardinality", "SimpleAggregateFunction"].contains(wrapper) else { break }
            isNullable = isNullable || wrapper == "Nullable"
            name = inner
        }
        self.name = name
        self.isNullable = isNullable
        kind = Self.kind(of: name)
    }

    var holdsFloats: Bool {
        switch kind {
        case .float: true
        case .array(let element): element.holdsFloats
        default: false
        }
    }

    // The first value past the range, by the bits that hold its magnitude.
    private static let powersOfTwo = [
        7: "128", 8: "256", 15: "32768", 16: "65536", 31: "2147483648", 32: "4294967296",
        63: "9223372036854775808", 64: "18446744073709551616",
        127: "170141183460469231731687303715884105728", 128: "340282366920938463463374607431768211456",
        255: "57896044618658097711785492504343953926634992332820282019728792003956564819968",
        256: "115792089237316195423570985008687907853269984665640564039457584007913129639936"
    ]

    private static func kind(of name: String) -> Kind {
        let (base, arguments) = call(name) ?? (name, [])
        let numbers = arguments.compactMap { Int($0) }
        switch base {
        case "Decimal":
            return numbers.isEmpty ? .other : .decimal(precision: numbers[0], scale: numbers.count > 1 ? numbers[1] : 0)
        case "Float64": return .float(isDouble: true)
        case "Float32": return .float(isDouble: false)
        case "BFloat16": return .brainFloat
        case "Date": return .date("1970-01-01"..."2149-06-06")
        case "Date32": return .date("1900-01-01"..."2299-12-31")
        case "DateTime": return .moment("1970-01-01"..."2106-02-07", fractionDigits: 0)
        case "DateTime64":
            let digits = numbers.first ?? 3
            return .moment("1900-01-01"...(digits == 9 ? "2262-04-11" : "2299-12-31"), fractionDigits: digits)
        case "Time": return .duration(fractionDigits: 0)
        case "Time64": return .duration(fractionDigits: numbers.first ?? 3)
        case "Array": return arguments.first.map { .array(ClickHouseCellType($0)) } ?? .other
        case "Tuple": return .tuple(arguments.map { ClickHouseCellType(withoutFieldName($0)) })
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
