import Foundation

// The PL/SQL unit a CREATE statement names. A compile error comes back with its line and text and without the unit, so
// the sentence above the errors reads it from the header.
nonisolated struct OraclePLSQLUnit: Sendable, Equatable {
    let type: String
    let name: String

    private static let modifiers: Set<String> = ["OR", "REPLACE", "EDITIONABLE", "NONEDITIONABLE"]
    private static let types: Set<String> = ["PROCEDURE", "FUNCTION", "PACKAGE", "TRIGGER", "TYPE"]

    static func definition(in sql: String) -> OraclePLSQLUnit? {
        var reader = OracleHeaderReader(sql)
        guard reader.nextWord() == "CREATE" else { return nil }
        var word = reader.nextWord()
        while let modifier = word, modifiers.contains(modifier) {
            word = reader.nextWord()
        }
        guard let kind = word, types.contains(kind) else { return nil }
        var type = kind
        if kind == "PACKAGE" || kind == "TYPE", reader.peekWord() == "BODY" {
            _ = reader.nextWord()
            type = "\(kind) BODY"
        }
        if reader.peekWord() == "IF" {
            _ = reader.nextWord()
            guard reader.nextWord() == "NOT", reader.nextWord() == "EXISTS" else { return nil }
        }
        guard let first = reader.nextIdentifier() else { return nil }
        guard reader.consumePeriod() else { return OraclePLSQLUnit(type: type, name: first) }
        return reader.nextIdentifier().map { OraclePLSQLUnit(type: type, name: $0) }
    }
}

nonisolated struct OracleCompilationError: Sendable, Equatable {
    let line: Int
    let column: Int
    let text: String

    // The core writes a compile error as `line:column text`.
    init?(notice: String) {
        guard let space = notice.firstIndex(of: " ") else { return nil }
        let position = notice[..<space].split(separator: ":")
        guard position.count == 2, let line = Int(position[0]), let column = Int(position[1]) else { return nil }
        self.line = line
        self.column = column
        text = notice[space...].trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func message(for errors: [OracleCompilationError], unit: OraclePLSQLUnit?) -> String {
        let header = unit.map {
            String(format: String(localized: "%1$@ %2$@ was created with compilation errors:"), $0.type, $0.name)
        }
        let lines = errors.map { error in
            String(
                format: String(localized: "Line %1$lld, column %2$lld: %3$@"),
                Int64(error.line), Int64(error.column), error.text
            )
        }
        return ([header].compactMap { $0 } + lines).joined(separator: "\n")
    }
}

nonisolated private struct OracleHeaderReader {
    private var rest: Substring.UnicodeScalarView

    init(_ sql: String) {
        rest = Substring(sql).unicodeScalars
    }

    mutating func nextWord() -> String? {
        skipTrivia()
        let word = rest.prefix(while: Self.isWordScalar)
        guard !word.isEmpty else { return nil }
        rest = rest.dropFirst(word.count)
        return String(word).uppercased()
    }

    func peekWord() -> String? {
        var copy = self
        return copy.nextWord()
    }

    mutating func nextIdentifier() -> String? {
        skipTrivia()
        guard rest.first == "\"" else { return nextWord() }
        rest = rest.dropFirst()
        var name = String.UnicodeScalarView()
        while let scalar = rest.popFirst() {
            guard scalar == "\"" else {
                name.append(scalar)
                continue
            }
            guard rest.first == "\"" else { return String(name) }
            rest = rest.dropFirst()
            name.append(scalar)
        }
        return nil
    }

    mutating func consumePeriod() -> Bool {
        skipTrivia()
        guard rest.first == "." else { return false }
        rest = rest.dropFirst()
        return true
    }

    private mutating func skipTrivia() {
        while let scalar = rest.first {
            if scalar.properties.isWhitespace {
                rest = rest.dropFirst()
            } else if rest.starts(with: "--".unicodeScalars) {
                rest = rest.drop { $0 != "\n" }
            } else if rest.starts(with: "/*".unicodeScalars) {
                rest = rest.dropFirst(2)
                while !rest.isEmpty, !rest.starts(with: "*/".unicodeScalars) {
                    rest = rest.dropFirst()
                }
                rest = rest.dropFirst(2)
            } else {
                return
            }
        }
    }

    private static func isWordScalar(_ scalar: Unicode.Scalar) -> Bool {
        scalar.properties.isAlphabetic || ("0"..."9").contains(scalar) || scalar == "_" || scalar == "$" || scalar == "#"
    }
}
