import Foundation

// The values a CHECK admits when the whole clause compares one column with string literals, as MariaDB prints a
// column's own check. Read over scalars: a combining mark after a quote would hide it inside one grapheme.
nonisolated public enum MySQLCheckValueList {
    public struct Values: Equatable, Sendable {
        public let column: String
        public let values: [String]

        public init(column: String, values: [String]) {
            self.column = column
            self.values = values
        }
    }

    // MariaDB prints a one-item `IN` as `=`.
    public static func parse(_ clause: String) -> Values? {
        let scalars = Array(clause.unicodeScalars)
        var index = 0
        var depth = 0
        while true {
            index = skippingSpace(scalars, from: index)
            guard index < scalars.count, scalars[index] == "(" else { break }
            depth += 1
            index += 1
        }
        guard let core = comparison(scalars, from: index) else { return nil }
        index = core.end
        for _ in 0..<depth {
            index = skippingSpace(scalars, from: index)
            guard index < scalars.count, scalars[index] == ")" else { return nil }
            index += 1
        }
        guard skippingSpace(scalars, from: index) == scalars.count, !core.values.isEmpty else { return nil }
        return Values(column: core.column, values: core.values)
    }

    // Only a check of the column itself names its values; a column's own check may name another column.
    public static func values(ofCheck clause: String, on column: String) -> [String]? {
        guard let list = parse(clause), list.column.caseInsensitiveCompare(column) == .orderedSame else { return nil }
        return list.values
    }

    private struct Comparison {
        let column: String
        let values: [String]
        let end: Int
    }

    private enum Item {
        case value(String, end: Int)
        case null(end: Int)

        var end: Int {
            switch self {
            case .value(_, let end), .null(let end): end
            }
        }
    }

    private static func comparison(_ scalars: [Unicode.Scalar], from start: Int) -> Comparison? {
        guard let name = quotedName(scalars, from: start) else { return nil }
        var index = skippingSpace(scalars, from: name.end)
        if index < scalars.count, scalars[index] == "=" {
            guard let item = item(scalars, from: skippingSpace(scalars, from: index + 1)) else { return nil }
            return Comparison(column: name.name, values: values(of: [item]), end: item.end)
        }
        guard isWord("in", in: scalars, at: index) else { return nil }
        index = skippingSpace(scalars, from: index + 2)
        guard index < scalars.count, scalars[index] == "(" else { return nil }
        var items: [Item] = []
        index += 1
        while true {
            guard let item = item(scalars, from: skippingSpace(scalars, from: index)) else { return nil }
            items.append(item)
            index = skippingSpace(scalars, from: item.end)
            guard index < scalars.count else { return nil }
            if scalars[index] == ")" {
                return Comparison(column: name.name, values: values(of: items), end: index + 1)
            }
            guard scalars[index] == "," else { return nil }
            index += 1
        }
    }

    // A NULL item makes the comparison unknown for every other value, which a CHECK lets through, so the list names
    // no set to pick from.
    private static func values(of items: [Item]) -> [String] {
        var seen: Set<[Unicode.Scalar]> = []
        var values: [String] = []
        for item in items {
            guard case .value(let value, _) = item else { return [] }
            guard seen.insert(exactly(value)).inserted else { continue }
            values.append(value)
        }
        return values
    }

    // Exact scalars: whether two spellings are one value is the column collation's call, not this list's.
    private static func exactly(_ value: String) -> [Unicode.Scalar] {
        Array(value.unicodeScalars)
    }

    private static func quotedName(_ scalars: [Unicode.Scalar], from start: Int) -> (name: String, end: Int)? {
        guard start < scalars.count, scalars[start] == "`" || scalars[start] == "\"" else { return nil }
        let quote = scalars[start]
        var name = String.UnicodeScalarView()
        var index = start + 1
        while index < scalars.count {
            guard scalars[index] == quote else {
                name.append(scalars[index])
                index += 1
                continue
            }
            guard index + 1 < scalars.count, scalars[index + 1] == quote else { return (String(name), index + 1) }
            name.append(quote)
            index += 2
        }
        return nil
    }

    // A literal under a charset introducer is that charset's bytes (`_ucs2'AB'` is U+4142), so it names no text to offer.
    private static func item(_ scalars: [Unicode.Scalar], from start: Int) -> Item? {
        if isWord("null", in: scalars, at: start) { return .null(end: start + 4) }
        guard start < scalars.count, scalars[start] == "'",
              let literal = MySQLLiteralSpelling.backslashLiteral(in: scalars, openingAt: start)
        else { return nil }
        return .value(literal.value, end: literal.end)
    }

    private static func isWord(_ word: String, in scalars: [Unicode.Scalar], at start: Int) -> Bool {
        let letters = Array(word.unicodeScalars)
        guard start + letters.count <= scalars.count else { return false }
        for (offset, letter) in letters.enumerated() {
            guard String(scalars[start + offset]).lowercased() == String(letter) else { return false }
        }
        let next = start + letters.count
        return next == scalars.count || !isWordScalar(scalars[next])
    }

    private static func isWordScalar(_ scalar: Unicode.Scalar) -> Bool {
        scalar == "_" || ("a"..."z").contains(scalar) || ("A"..."Z").contains(scalar) || ("0"..."9").contains(scalar)
    }

    private static func skippingSpace(_ scalars: [Unicode.Scalar], from start: Int) -> Int {
        var index = start
        while index < scalars.count, scalars[index].properties.isWhitespace {
            index += 1
        }
        return index
    }
}
