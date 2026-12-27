import Foundation
import TableProFFI

// PluginKit has one text for what follows DEFAULT, so Oracle's ON NULL stands in front of the value there. It has to
// come back that way: a plain DEFAULT in its place turns it off and makes the column nullable.
nonisolated struct OracleColumnDefault: Equatable {
    let sql: String
    let onNull: EngineDefaultOnNull?

    init?(_ column: StructureColumn) {
        guard !column.generated, column.identity == nil, let value = column.defaultValue else { return nil }
        sql = value
        onNull = column.defaultOnNull
    }

    init(text: String) {
        let clauses: [(words: [String], onNull: EngineDefaultOnNull)] = [
            (["ON", "NULL", "FOR", "INSERT", "AND", "UPDATE"], .insertAndUpdate),
            (["ON", "NULL", "FOR", "INSERT", "ONLY"], .insert),
            (["ON", "NULL"], .insert),
        ]
        for clause in clauses {
            guard let rest = Self.text(text, after: clause.words) else { continue }
            (sql, onNull) = (rest, clause.onNull)
            return
        }
        (sql, onNull) = (text, nil)
    }

    var text: String {
        switch onNull {
        case .insert: "ON NULL \(sql)"
        case .insertAndUpdate: "ON NULL FOR INSERT AND UPDATE \(sql)"
        case nil: sql
        }
    }

    private static func text(_ text: String, after words: [String]) -> String? {
        var rest = Substring(text)
        for word in words {
            rest = rest.drop(while: \.isWhitespace)
            guard rest.prefix(word.count).uppercased() == word else { return nil }
            rest = rest.dropFirst(word.count)
            guard rest.first?.isWhitespace == true else { return nil }
        }
        return String(rest.drop(while: \.isWhitespace))
    }
}
