//
//  IndexDefinition+Spelling.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// What the server's own spelling says and no field does.
extension EditableIndexDefinition {
    // What SQL Server's driver lists for a filter the login isn't told.
    var hasUnreadFilter: Bool { whereClause == String(localized: "Can't be read with this login") }

    // Compare and Copy To show it for an index they leave out.
    var notCreatedNote: String? {
        guard hasUnreadFilter else { return nil }
        return String(
            format: String(localized: "Index %@ isn't created, because its filter can't be read with this login."), name
        )
    }

    // PostgreSQL's `NULLS FIRST` or `NULLS LAST` beside each key. Nil where the spelling isn't there or can't be cut.
    var keyNullsOrder: [String]? {
        guard let ddlMethodAndKeys else { return nil }
        guard ddlMethodAndKeys.contains(" NULLS ") else { return columns.map { _ in "" } }
        return spelling?.parts.map(Self.nullsOrder)
    }

    // MySQL's INVISIBLE or MariaDB's IGNORED, either of which the optimizer leaves out.
    var isHidden: Bool { hiddenWord != nil }

    // The comment MySQL or MariaDB keeps on the index.
    var catalogComment: String? {
        guard !namesMethodFirst, var options = spelling?.rest else { return nil }
        if let hiddenWord { options.removeLast(hiddenWord.count + 1) }
        guard options.hasSuffix("'"), let start = options.range(of: " COMMENT '")?.upperBound else { return nil }
        return options[start...].dropLast()
            .replacingOccurrences(of: "''", with: "'", options: .literal)
            .replacingOccurrences(of: "\\\\", with: "\\", options: .literal)
    }

    var spellingWithoutHiddenWord: String? {
        guard let hiddenWord, let ddlMethodAndKeys else { return nil }
        return String(ddlMethodAndKeys.dropLast(hiddenWord.count + 1))
    }

    var spellingWithoutKeyOrder: String? {
        guard let spelling else { return nil }
        let keys = spelling.parts.map { SQLIndexKeyList.withoutSortOrder($0, lexicalFeatures: spellingFeatures) }
        return "(\(keys.joined(separator: ", ")))\(spelling.rest)"
    }

    private var hiddenWord: String? {
        guard !namesMethodFirst, let options = spelling?.rest else { return nil }
        return ["INVISIBLE", "IGNORED"].first { options.hasSuffix(" \($0)") }
    }

    // What an index written from the fields of `edited` loses, such as `COLLATE "C"`, `NULLS LAST` or an operator
    // class. Nil where the spelling can't be cut, so nobody can tell.
    func clausesLost(by edited: EditableIndexDefinition) -> [String]? {
        guard ddlMethodAndKeys != nil, edited.ddlMethodAndKeys == nil else { return [] }
        guard let spelling else { return nil }
        var clauses: [String] = []
        for (column, part) in zip(columns, spelling.parts) where edited.columns.contains(column) {
            guard let clause = clause(besides: column, in: part) else { return nil }
            clauses.append(clause)
        }
        // Another access method on PostgreSQL has other operator classes and no order.
        if edited.type != type, namesMethodFirst {
            clauses = clauses.filter { $0.hasPrefix("COLLATE ") }
        }
        clauses += Self.clauses(afterKeys: spelling.rest, lexicalFeatures: spellingFeatures)
        return clauses.filter { !$0.isEmpty && (edited.isUnique || $0 != Self.nullsNotDistinct) }
    }

    private static let nullsNotDistinct = "NULLS NOT DISTINCT"

    // PostgreSQL's spelling starts with the access method; the other engines' start with the keys.
    private var namesMethodFirst: Bool { ddlMethodAndKeys?.hasPrefix("USING ") == true }

    private var spellingFeatures: SQLLexicalFeatures {
        namesMethodFirst ? [.escapeStringPrefix, .taggedDollarQuotes] : [.backtickQuotes, .bracketQuotedIdentifiers]
    }

    private var spelling: (parts: [String], rest: String)? {
        guard let ddlMethodAndKeys,
              let statement = SQLIndexKeyList.statement(ddlMethodAndKeys, lexicalFeatures: spellingFeatures),
              statement.keyParts.count == columns.count,
              let list = ddlMethodAndKeys.range(of: "(\(statement.keyList))", options: .literal) else { return nil }
        return (statement.keyParts, String(ddlMethodAndKeys[list.upperBound...]))
    }

    private func clause(besides column: String, in part: String) -> String? {
        let nullsOrder = Self.nullsOrder(of: part)
        let body = Self.trimmed(part.dropLast(nullsOrder.count))
        let key = SQLIndexKeyList.withoutSortOrder(body, lexicalFeatures: spellingFeatures)
        guard var beside = expressions.contains(column)
            ? Self.text(afterExpression: column, in: key, lexicalFeatures: spellingFeatures)
            : Self.text(afterName: column, in: key) else { return nil }
        if let length = columnPrefixes[column].map({ "(\($0))" }), beside.hasPrefix(length) {
            beside = Self.trimmed(beside.dropFirst(length.count))
        }
        return [beside, nullsOrder].filter { !$0.isEmpty }.joined(separator: " ")
    }

    private static func text(afterName name: String, in key: String) -> String? {
        let quoted = [("\"", "\""), ("`", "`"), ("[", "]"), ("'", "'")].map { open, close in
            open + name.replacingOccurrences(of: close, with: close + close, options: .literal) + close
        }
        let options: String.CompareOptions = [.anchored, .caseInsensitive]
        if let end = quoted.lazy.compactMap({ key.range(of: $0, options: options)?.upperBound }).first {
            return trimmed(key[end...])
        }
        guard let end = key.range(of: name, options: options)?.upperBound else { return nil }
        let rest = key[end...]
        guard let next = rest.first else { return "" }
        return next.isLetter || next.isNumber || next == "_" || next == "$" ? nil : trimmed(rest)
    }

    // PostgreSQL writes a key as a call or in parentheses, whatever the field's spelling of it, so the first group at
    // the outside ends it and an operator class with options comes after.
    private static func text(
        afterExpression expression: String,
        in key: String,
        lexicalFeatures: SQLLexicalFeatures
    ) -> String? {
        if key.hasPrefix(expression) { return trimmed(key.dropFirst(expression.count)) }
        guard let list = SQLIndexKeyList.statement(key, lexicalFeatures: lexicalFeatures)?.keyList,
              let group = key.range(of: "(\(list))", options: .literal) else { return nil }
        return trimmed(key[group.upperBound...])
    }

    // `INCLUDE` and MySQL's `USING BTREE` are fields. Whatever isn't known here is named as it stands.
    private static func clauses(afterKeys text: String, lexicalFeatures: SQLLexicalFeatures) -> [String] {
        var rest = trimmed(text)
        var clauses: [String] = []
        while !rest.isEmpty {
            if let known = ["USING BTREE", "USING HASH", nullsNotDistinct].first(where: { rest.hasPrefix($0) }) {
                if known == nullsNotDistinct { clauses.append(known) }
                rest = trimmed(rest.dropFirst(known.count))
            } else if rest.hasPrefix("INCLUDE (") || rest.hasPrefix("WITH ("),
                      let list = SQLIndexKeyList.statement(rest, lexicalFeatures: lexicalFeatures)?.keyList,
                      let group = rest.range(of: "(\(list))", options: .literal) {
                if rest.hasPrefix("WITH (") { clauses.append(String(rest[..<group.upperBound])) }
                rest = trimmed(rest[group.upperBound...])
            } else {
                clauses.append(rest)
                rest = ""
            }
        }
        return clauses
    }

    private static func nullsOrder(of part: String) -> String {
        ["NULLS FIRST", "NULLS LAST"].first { part.hasSuffix(" \($0)") } ?? ""
    }

    private static func trimmed(_ text: some StringProtocol) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
