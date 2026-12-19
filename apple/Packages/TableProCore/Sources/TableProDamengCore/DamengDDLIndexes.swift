import Foundation

public enum DamengDDLIndexes {
    // One `ALL_IND_COLUMNS` row of an index, with the index's `INDEXDEF(id, 1)` text when the query has it.
    public struct Row: Sendable, Equatable {
        public var name: String
        public var isUnique: Bool
        public var column: String
        public var isDescending: Bool
        public var indexType: String
        public var isGenerated: Bool
        public var definition: String?

        public init(
            name: String,
            isUnique: Bool,
            column: String,
            isDescending: Bool = false,
            indexType: String = "NORMAL",
            isGenerated: Bool = false,
            definition: String? = nil
        ) {
            self.name = name
            self.isUnique = isUnique
            self.column = column
            self.isDescending = isDescending
            self.indexType = indexType
            self.isGenerated = isGenerated
            self.definition = definition
        }
    }

    // A `CREATE ... INDEX` per index, in the order the rows arrive.
    //
    // Measured on DM8 8.1: a VIRTUAL index is the helper DM adds for a foreign key, and a generated CLUSTER one is the
    // table's rowid cluster, so neither is recreated. A function-based index lists only its base column, at position
    // -1 with DESCEND 'DESC' whatever the order, so it is written only from its definition, and one without a
    // readable definition fails the script rather than leaving out an index that may enforce uniqueness.
    public static func createStatements(
        rows: [Row],
        schema: String,
        table: String,
        quote: (String) -> String
    ) throws -> [String] {
        var order: [String] = []
        var grouped: [String: [Row]] = [:]
        for row in rows {
            if grouped[row.name] == nil { order.append(row.name) }
            grouped[row.name, default: []].append(row)
        }
        let target = "\(quote(schema)).\(quote(table))"
        return try order.compactMap { name -> String? in
            guard let indexRows = grouped[name], let first = indexRows.first else { return nil }
            let type = first.indexType.uppercased()
            if type == "VIRTUAL" || (type == "CLUSTER" && first.isGenerated) { return nil }
            let index = "\(quote(schema)).\(quote(name))"
            if let definition = indexRows.lazy.compactMap(\.definition).first, let parts = definitionParts(definition) {
                return "CREATE \(prefix(parts.modifiers))INDEX \(index) ON \(target) (\(parts.keys));"
            }
            guard !type.hasPrefix("FUNCTION-BASED") else { throw DamengTableDDLError.unwritableIndex(name: name) }
            var modifiers: [String] = []
            if first.isUnique { modifiers.append("UNIQUE") }
            if type == "CLUSTER" { modifiers.append("CLUSTER") }
            let keys = indexRows.map { quote($0.column) + ($0.isDescending ? " DESC" : "") }
            return "CREATE \(prefix(modifiers))INDEX \(index) ON \(target) (\(keys.joined(separator: ", ")));"
        }
    }

    // The structure editor's index. `methodAndKeys` is the server's own key list, written as it came; otherwise a
    // column is quoted and an expression parenthesised, which DM8 accepts (`((UPPER("Pid")) DESC, "B")`).
    public static func createIndex(
        name: String,
        table: String,
        columns: [String],
        expressions: Set<String>,
        isUnique: Bool,
        methodAndKeys: String?,
        quote: (String) -> String
    ) -> String {
        let unique = isUnique ? "UNIQUE " : ""
        let head = "CREATE \(unique)INDEX \(quote(name)) ON \(table)"
        if let methodAndKeys = methodAndKeys?.trimmingCharacters(in: .whitespacesAndNewlines), !methodAndKeys.isEmpty {
            return "\(head) \(methodAndKeys)"
        }
        let keys = columns.map { expressions.contains($0) ? "(\($0))" : quote($0) }
        return "\(head) (\(keys.joined(separator: ", ")))"
    }

    // `CREATE UNIQUE  INDEX "I" ON "S"."T"("A" DESC,UPPER("B")) STORAGE(ON "MAIN", CLUSTERBTR) ;` as INDEXDEF and
    // `DBMS_METADATA.GET_DDL('INDEX', ...)` write it: the words between CREATE and INDEX, and the key list. Nil for any
    // other shape.
    public static func definitionParts(_ definition: String) -> (modifiers: [String], keys: String)? {
        var cursor = Cursor(scalars: Array(definition.unicodeScalars))
        cursor.skipBlanks()
        guard cursor.word()?.uppercased() == "CREATE" else { return nil }
        var modifiers: [String] = []
        while true {
            cursor.skipBlanks()
            guard let word = cursor.word() else { return nil }
            if word.uppercased() == "INDEX" { break }
            modifiers.append(word.uppercased())
        }
        cursor.skipBlanks()
        guard cursor.qualifiedName() else { return nil }
        cursor.skipBlanks()
        guard cursor.word()?.uppercased() == "ON" else { return nil }
        cursor.skipBlanks()
        guard cursor.qualifiedName() else { return nil }
        cursor.skipBlanks()
        guard let keys = cursor.parenthesized() else { return nil }
        let trimmed = keys.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : (modifiers, trimmed)
    }

    private static func prefix(_ modifiers: [String]) -> String {
        modifiers.isEmpty ? "" : modifiers.joined(separator: " ") + " "
    }

    private struct Cursor {
        let scalars: [Unicode.Scalar]
        var index = 0

        mutating func skipBlanks() {
            while index < scalars.count, scalars[index].properties.isWhitespace { index += 1 }
        }

        mutating func word() -> String? {
            let start = index
            while index < scalars.count, isWordScalar(scalars[index]) { index += 1 }
            guard index > start else { return nil }
            return String(String.UnicodeScalarView(scalars[start..<index]))
        }

        // `"S"."T"`, `S.T` or one part of either.
        mutating func qualifiedName() -> Bool {
            repeat {
                if index < scalars.count, scalars[index] == "\"" {
                    guard skipQuoted("\"") else { return false }
                } else if word() == nil {
                    return false
                }
                guard index < scalars.count, scalars[index] == "." else { return true }
                index += 1
            } while true
        }

        // The text inside the parentheses at the cursor, with quoted names and literals kept whole.
        mutating func parenthesized() -> String? {
            guard index < scalars.count, scalars[index] == "(" else { return nil }
            index += 1
            let start = index
            var depth = 1
            while index < scalars.count {
                let scalar = scalars[index]
                if scalar == "\"" || scalar == "'" {
                    guard skipQuoted(scalar) else { return nil }
                    continue
                }
                if scalar == "(" { depth += 1 }
                if scalar == ")" {
                    depth -= 1
                    if depth == 0 {
                        let keys = String(String.UnicodeScalarView(scalars[start..<index]))
                        index += 1
                        return keys
                    }
                }
                index += 1
            }
            return nil
        }

        // A doubled quote stays inside, as the server doubles it in `"IX_Q""x"`.
        private mutating func skipQuoted(_ quote: Unicode.Scalar) -> Bool {
            index += 1
            while index < scalars.count {
                if scalars[index] == quote {
                    if index + 1 < scalars.count, scalars[index + 1] == quote {
                        index += 2
                        continue
                    }
                    index += 1
                    return true
                }
                index += 1
            }
            return false
        }

        private func isWordScalar(_ scalar: Unicode.Scalar) -> Bool {
            scalar == "_" || scalar == "$" || scalar == "#" || scalar.properties.isAlphabetic
                || scalar.properties.numericType != nil
        }
    }
}
