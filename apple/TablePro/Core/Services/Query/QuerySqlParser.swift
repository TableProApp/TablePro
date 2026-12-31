import Foundation
import TableProPluginKit
import TableProSQLGrammar

enum QuerySqlParser {
    private static let mongoCollectionRegex = try? NSRegularExpression(
        pattern: #"^\s*db\.(\w+)\."#,
        options: []
    )

    private static let mongoBracketCollectionRegex = try? NSRegularExpression(
        pattern: #"^\s*db\["([^"]+)"\]"#,
        options: []
    )

    private static let mongoGetCollectionRegex = try? NSRegularExpression(
        pattern: #"^\s*db\.getCollection\(\s*"((?:[^"\\]|\\.)*)"\s*\)"#,
        options: []
    )

    // The generated UPDATE and DELETE leave the table unqualified, so a schema other than the session's stays read-only.
    static func extractTableName(
        from sql: String,
        dialect: SqlDialect = .generic,
        readings: SQLLexicalReadings = .single(.ansi),
        browseSchema: String? = nil
    ) -> String? {
        if let source = SelectSourceTableParser.singleSourceTable(in: sql, dialect: dialect, readings: readings) {
            guard let schema = source.schema else { return source.name }
            guard let browseSchema, matchesSessionSchema(schema, browseSchema) else { return nil }
            return source.name
        }

        let nsRange = NSRange(sql.startIndex..., in: sql)

        if let regex = mongoGetCollectionRegex,
           let match = regex.firstMatch(in: sql, options: [], range: nsRange),
           let range = Range(match.range(at: 1), in: sql) {
            return MongoCollectionAccessor.unescape(String(sql[range]))
        }

        if let regex = mongoBracketCollectionRegex,
           let match = regex.firstMatch(in: sql, options: [], range: nsRange),
           let range = Range(match.range(at: 1), in: sql) {
            return String(sql[range])
        }

        if let regex = mongoCollectionRegex,
           let match = regex.firstMatch(in: sql, options: [], range: nsRange),
           let range = Range(match.range(at: 1), in: sql) {
            return String(sql[range])
        }

        return nil
    }

    // Case folds on every engine that reaches here, so ignoring case cannot widen the write target.
    private static func matchesSessionSchema(_ parsed: String, _ session: String) -> Bool {
        parsed.compare(session, options: .caseInsensitive) == .orderedSame
    }

    // In place of the statement's own sort, ahead of every clause after it: dropping the user's LIMIT ran the
    // statement under the app's row cap instead, and dropping a lock or an OPTION changed what it does.
    static func applyingOrderBy(
        _ orderClause: String,
        to sql: String,
        grammar: SQLLexicalGrammar,
        dialect: SQLDialectDescriptor? = nil
    ) -> String {
        let trimmed = sql.trimmingCharacters(in: .whitespacesAndNewlines)
        let buffer = trimmed as NSString
        let sort = SQLStatementRowLimit.sortClauseRange(trimmed, grammar: grammar)
        let head = buffer.substring(to: sort.location).trimmingCharacters(in: .whitespacesAndNewlines)
        let tail = buffer.substring(from: NSMaxRange(sort)).trimmingCharacters(in: .whitespacesAndNewlines)
        let clause: String
        if orderClause.isEmpty {
            // A tie-based limit, and T-SQL's OFFSET ... FETCH, fail without a sort, so clearing keeps the statement's
            // own. A stand-in such as `ORDER BY (SELECT NULL)` fails on a DISTINCT or a UNION.
            let leadingWord = tail.prefix { $0.isLetter }.uppercased()
            let tailNeedsSort = (leadingWord == "OFFSET" || leadingWord == "FETCH") && offsetFetchNeedsSort(dialect)
            if tailNeedsSort || SQLStatementRowLimit.limitsWithTies(trimmed, grammar: grammar) { return trimmed }
            clause = ""
        } else {
            clause = "ORDER BY \(orderClause)"
        }
        let rest = [clause, tail].filter { !$0.isEmpty }.joined(separator: " ")
        guard !head.isEmpty, !rest.isEmpty else { return head + rest }
        // A `--` comment ends at the line break, so what follows one goes on a line of its own.
        let separator = SQLStatementRowLimit.endsInLineComment(head, grammar: grammar) ? "\n" : " "
        return head + separator + rest
    }

    // A dialect that pages with OFFSET ... FETCH and fills in a sort for it needs one there.
    private static func offsetFetchNeedsSort(_ dialect: SQLDialectDescriptor?) -> Bool {
        guard let dialect, dialect.paginationStyle == .offsetFetch else { return false }
        return !dialect.offsetFetchOrderBy.isEmpty
    }

    static func parseSQLiteCheckConstraintValues(createSQL: String, columnName: String) -> [String]? {
        let escapedName = NSRegularExpression.escapedPattern(for: columnName)
        let pattern = "CHECK\\s*\\(\\s*\"?\(escapedName)\"?\\s+IN\\s*\\(([^)]+)\\)\\s*\\)"
        guard let regex = try? NSRegularExpression(pattern: pattern, options: .caseInsensitive) else {
            return nil
        }
        let nsString = createSQL as NSString
        guard let match = regex.firstMatch(
            in: createSQL,
            range: NSRange(location: 0, length: nsString.length)
        ), match.numberOfRanges > 1 else {
            return nil
        }
        return quotedListValues(nsString.substring(with: match.range(at: 1)))
    }

    // Each item a quoted literal, a cast after it allowed (CockroachDB writes `'a':::STRING`). Any other item means the
    // list is not a set of strings to pick from; a bare NULL makes the check admit every value (#4424).
    private static func quotedListValues(_ list: String) -> [String]? {
        var values: [String] = []
        var rest = Substring(list)
        while true {
            rest = rest.drop(while: \.isWhitespace)
            if rest.first == "'" {
                var value = ""
                var index = rest.index(after: rest.startIndex)
                var closed = false
                while index < rest.endIndex {
                    let character = rest[index]
                    index = rest.index(after: index)
                    if character == "'" {
                        guard index < rest.endIndex, rest[index] == "'" else {
                            closed = true
                            break
                        }
                        index = rest.index(after: index)
                    }
                    value.append(character)
                }
                guard closed else { return nil }
                values.append(value)
                rest = rest[index...].drop(while: \.isWhitespace)
                if rest.hasPrefix("::") {
                    rest = rest.drop { $0 != "," }
                }
            } else {
                return nil
            }
            rest = rest.drop(while: \.isWhitespace)
            guard let next = rest.first else { break }
            guard next == "," else { return nil }
            rest = rest.dropFirst()
        }
        return values.isEmpty ? nil : values
    }
}

// What `extractTableName` reads from the connection and its session, held as a value so a parse can run off the main actor.
struct TableNameReading: Equatable, Sendable {
    let dialect: SqlDialect
    let readings: SQLLexicalReadings
    let browseSchema: String?

    func tableName(in sql: String) -> String? {
        QuerySqlParser.extractTableName(from: sql, dialect: dialect, readings: readings, browseSchema: browseSchema)
    }

    // The tables a result's columns are matched against. A subquery can put another table's values in a column, so
    // then the rules also match by column name alone.
    func maskingTables(in sql: String, reading tableName: String?, by policy: MaskingPolicy) -> [String?] {
        guard !policy.isEmpty, let tableName else { return [tableName] }
        return SelectSourceTableParser.hasSubquery(in: sql, dialect: dialect, readings: readings) ? [tableName, nil] : [tableName]
    }
}
