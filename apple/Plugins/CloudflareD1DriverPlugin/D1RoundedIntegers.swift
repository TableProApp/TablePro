//
//  D1RoundedIntegers.swift
//  TablePro
//

import Foundation
import TableProSQLGrammar

// D1 answers in JSON and rounds an integer past 2^53 on its way there, so two rows whose keys differ in the last digit
// come back with the same key and an edit of one changes the other. Nothing in the answer tells such a number from a
// whole real, so the read is sent again with every integer asked for as text.
nonisolated enum D1RoundedIntegers {
    static let largestExact = 9_007_199_254_740_991
    static let roundedMark = "≈"

    /// The columns with a number D1 may have rounded, in order.
    static func columns(in results: D1RawResults) -> [Int] {
        var found: Set<Int> = []
        for row in results.rows ?? [] {
            for (index, value) in row.enumerated() where value.mayBeRounded && !results.exactColumns.contains(index) {
                found.insert(index)
            }
        }
        return found.sorted()
    }

    /// `query` with each integer as its digits, or nil when it is not one read that can stand inside another. SQLite
    /// keeps the order of the rows, since the outer SELECT has no order, join or aggregate of its own.
    static func exactRead(_ query: String, columnCount: Int, grammar: SQLLexicalGrammar) -> String? {
        guard columnCount > 0, var statement = SQLStatementRowLimit.boundableRead(query, grammar: grammar) else {
            return nil
        }
        statement = statement.trimmingCharacters(in: .whitespacesAndNewlines)
        while statement.hasSuffix(";") {
            statement = String(statement.dropLast()).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let names = (0..<columnCount).map { "c\($0)" }
        let values = names.map { "CASE WHEN typeof(\($0)) = 'integer' THEN CAST(\($0) AS TEXT) ELSE \($0) END" }
        // The parenthesis goes on a line of its own, so a trailing `--` comment cannot swallow it. Unless it is
        // materialized, SQLite puts each column's expression in all three places that name it.
        return """
            WITH tablepro_read(\(names.joined(separator: ", "))) AS MATERIALIZED (\(statement)
            ) SELECT \(values.joined(separator: ", ")) FROM tablepro_read
            """
    }

    /// The first number in `cells`' rounded form that a statement carries, as a parameter or as a literal. The app edits
    /// a cell that shows one like any other, and its text is neither the row's key nor the number.
    static func marked(in sql: String, params: [Any?]?, grammar: SQLLexicalGrammar) -> String? {
        if let parameter = params?.lazy.compactMap({ $0 as? String }).first(where: isMarked) { return parameter }
        guard sql.contains(roundedMark) else { return nil }
        let text = sql as NSString
        var index = 0
        while index < text.length {
            guard let span = SQLNonCodeSpan.span(at: index, in: text, grammar: grammar) else {
                index += 1
                continue
            }
            let content = NSRange(location: span.start + 1, length: max(span.contentEnd - span.start - 1, 0))
            if span.kind == .quoted, text.substring(with: NSRange(location: span.start, length: 1)) == "'" {
                let literal = text.substring(with: content)
                if isMarked(literal) { return literal }
            }
            index = max(span.end, index + 1)
        }
        return nil
    }

    // Only what `cells` itself writes, so a text of the user's own that holds the sign is still saved.
    private static func isMarked(_ text: String) -> Bool {
        guard text.hasPrefix(roundedMark) else { return false }
        let number = String(text.dropFirst(roundedMark.count))
        if let value = Int(number) { return String(value) == number && D1Value.int(value).mayBeRounded }
        guard let value = Double(number) else { return false }
        return String(value) == number && D1Value.double(value).mayBeRounded
    }

    static func refusal(of number: String) -> String {
        String(
            format: String(localized: "%@ is a number D1 may have rounded, so the statement was not run. CAST(column AS TEXT) shows every digit."),
            number
        )
    }

    static func note(columns: [String]) -> String? {
        guard let first = columns.first else { return nil }
        return String(
            format: String(localized: "D1 may have rounded a whole number in %1$@. CAST(%2$@ AS TEXT) shows it with every digit."),
            columns.joined(separator: ", "), first
        )
    }
}
