import Foundation

// The panel's type for a parameter, read from the column the query compares it with: `status = :status`,
// `:since <= o.placed_at`. Only a plain comparison counts, outside literals and comments, and only when every table
// the column could belong to agrees; anything else keeps String, which binds every value.
enum QueryParameterTypeInference {
    struct ComparedColumn: Equatable {
        let qualifier: String?
        let column: String
    }

    struct TableReference: Equatable {
        let schema: String?
        let name: String
        let alias: String?
    }

    private static let name = #"[A-Za-z_][A-Za-z0-9_$]*"#
    private static let qualified = "(?:(\(name))\\.)?(\(name))"
    private static let comparison = #"\s*(?:=|<>|!=|<=|>=|<|>|\bLIKE\b|\bILIKE\b)\s*"#
    private static let parameter = #":([A-Za-z_][A-Za-z0-9_]*)"#

    private static let columnFirst = try? NSRegularExpression(
        pattern: qualified + comparison + parameter, options: [.caseInsensitive]
    )
    private static let parameterFirst = try? NSRegularExpression(
        pattern: parameter + comparison + qualified, options: [.caseInsensitive]
    )
    private static let tableReference = try? NSRegularExpression(
        pattern: "\\b(?:FROM|JOIN|UPDATE|INTO)\\s+\(qualified)(?:\\s+(?:AS\\s+)?(\(name)))?",
        options: [.caseInsensitive]
    )
    private static let notAliases: Set<String> = [
        "where", "on", "join", "left", "right", "inner", "outer", "cross", "full", "natural", "group", "order", "limit",
        "set", "values", "using", "union", "having", "window", "offset", "fetch", "for", "returning", "select",
    ]

    // Parameter name to the column it is compared with; the first comparison wins.
    static func comparedColumns(in sql: String) -> [String: ComparedColumn] {
        let text = masked(sql) as NSString
        let range = NSRange(location: 0, length: text.length)
        var columns: [String: ComparedColumn] = [:]
        columnFirst?.enumerateMatches(in: text as String, range: range) { match, _, _ in
            guard let match else { return }
            let parameterName = text.substring(with: match.range(at: 3))
            guard columns[parameterName] == nil else { return }
            columns[parameterName] = ComparedColumn(
                qualifier: optionalSubstring(text, match.range(at: 1)),
                column: text.substring(with: match.range(at: 2))
            )
        }
        parameterFirst?.enumerateMatches(in: text as String, range: range) { match, _, _ in
            guard let match else { return }
            let parameterName = text.substring(with: match.range(at: 1))
            guard columns[parameterName] == nil else { return }
            columns[parameterName] = ComparedColumn(
                qualifier: optionalSubstring(text, match.range(at: 2)),
                column: text.substring(with: match.range(at: 3))
            )
        }
        return columns
    }

    static func tableReferences(in sql: String) -> [TableReference] {
        let text = masked(sql) as NSString
        var tables: [TableReference] = []
        tableReference?.enumerateMatches(in: text as String, range: NSRange(location: 0, length: text.length)) { match, _, _ in
            guard let match else { return }
            let alias = optionalSubstring(text, match.range(at: 3)).flatMap { notAliases.contains($0.lowercased()) ? nil : $0 }
            let table = TableReference(
                schema: optionalSubstring(text, match.range(at: 1)),
                name: text.substring(with: match.range(at: 2)),
                alias: alias
            )
            if !tables.contains(table) { tables.append(table) }
        }
        return tables
    }

    // `columnTypes[i]` holds the columns of `tables[i]`, keyed by lowercased name.
    static func resolve(
        _ compared: [String: ComparedColumn],
        tables: [TableReference],
        columnTypes: [[String: ColumnType]]
    ) -> [String: QueryParameterType] {
        var types: [String: QueryParameterType] = [:]
        for (parameterName, column) in compared {
            let candidates = tables.indices.filter { index in
                guard let qualifier = column.qualifier?.lowercased() else { return true }
                return tables[index].alias?.lowercased() == qualifier || tables[index].name.lowercased() == qualifier
            }
            let found = candidates.compactMap { index in
                index < columnTypes.count ? columnTypes[index][column.column.lowercased()] : nil
            }
            let mapped = found.map(type(for:))
            guard let first = mapped.first, let type = first, mapped.allSatisfy({ $0 == type }) else { continue }
            types[parameterName] = type
        }
        return types
    }

    static func type(for column: ColumnType) -> QueryParameterType? {
        switch column {
        case .integer: return .integer
        case .decimal: return .decimal
        case .date, .timestamp, .datetime: return .date
        case .boolean: return .boolean
        case .text, .enumType, .set, .blob, .json, .spatial, .vector, .array: return nil
        }
    }

    // Only a parameter still at the panel's default, with nothing typed, takes the column's type.
    static func applying(_ types: [String: QueryParameterType], to parameters: [QueryParameter]) -> [QueryParameter] {
        parameters.map { parameter in
            guard parameter.type == .string, parameter.value.isEmpty, !parameter.isNull,
                  let type = types[parameter.name] else { return parameter }
            var typed = parameter
            typed.type = type
            return typed
        }
    }

    // String literals, quoted names and comments blanked to spaces, so text inside them never reads as a comparison.
    static func masked(_ sql: String) -> String {
        var units = Array(sql.utf16)
        let space: UInt16 = 0x20
        var index = 0
        func blank(_ range: Range<Int>) {
            for position in range where units[position] != 0x0A { units[position] = space }
        }
        while index < units.count {
            let unit = units[index]
            let next = index + 1 < units.count ? units[index + 1] : 0
            if unit == 0x2D, next == 0x2D {
                var end = index
                while end < units.count, units[end] != 0x0A { end += 1 }
                blank(index..<end)
                index = end
            } else if unit == 0x2F, next == 0x2A {
                var end = index + 2
                while end + 1 < units.count, !(units[end] == 0x2A && units[end + 1] == 0x2F) { end += 1 }
                end = min(end + 2, units.count)
                blank(index..<end)
                index = end
            } else if unit == 0x27 || unit == 0x22 || unit == 0x60 {
                var end = index + 1
                while end < units.count {
                    if units[end] == unit {
                        if end + 1 < units.count, units[end + 1] == unit {
                            end += 2
                            continue
                        }
                        break
                    }
                    end += 1
                }
                end = min(end + 1, units.count)
                blank(index..<end)
                index = end
            } else {
                index += 1
            }
        }
        return String(decoding: units, as: UTF16.self)
    }

    private static func optionalSubstring(_ text: NSString, _ range: NSRange) -> String? {
        range.location == NSNotFound ? nil : text.substring(with: range)
    }
}
