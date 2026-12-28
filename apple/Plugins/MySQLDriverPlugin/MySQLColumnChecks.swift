//
//  MySQLColumnChecks.swift
//  MySQLDriverPlugin
//
//  MariaDB's CHECK written on a column: where it is read from, which column owns it, and how a
//  MODIFY restates it.
//

import Foundation
import os
import TableProMySQLCore
import TableProPluginKit
import TableProSQLQuoting

/// MariaDB lists a column's own CHECK in `CHECK_CONSTRAINTS` with `LEVEL = 'Column'` and drops it on any
/// `MODIFY` that does not restate it. Measured on 11.4: the constraint keeps the name the column had when
/// the check was written through a rename, while the clause follows the rename, so the owner is the
/// column whose `SHOW CREATE TABLE` line ends with the clause. A `CHANGE` that restates the clause with
/// the new name keeps exactly one check.
internal enum MySQLColumnChecks {
    static func clausesQuery(schema: String, table: String) -> String {
        """
        SELECT CHECK_CLAUSE
        FROM INFORMATION_SCHEMA.CHECK_CONSTRAINTS
        WHERE CONSTRAINT_SCHEMA = '\(mysqlEscapeStringLiteral(schema))'
            AND TABLE_NAME = '\(mysqlEscapeStringLiteral(table))'
            AND LEVEL = 'Column'
        """
    }

    /// A name as the server prints it in `SHOW CREATE TABLE` and in a clause: backticked, or in double
    /// quotes under `ANSI_QUOTES`.
    static func printedNames(_ name: String) -> [String] {
        identifierQuotes.map { quoted(name, with: $0) }
    }

    // The catalog's utf8mb3 copy writes `?` for a character outside the BMP (13.0.2), so the clause comes from the line:
    // matched against the catalog, such a check was never placed and a MODIFY dropped it.
    static func ownChecks(columns: [String], createTable: String) -> [String: String] {
        var checks: [String: String] = [:]
        for column in columns {
            guard let line = columnLine(column, in: createTable),
                  let clause = trailingCheck(inLine: line)
            else { continue }
            checks[column] = clause
        }
        return checks
    }

    // MariaDB prints a column's own check last on its line, after the comment and any generation clause.
    static func trailingCheck(inLine line: Substring) -> String? {
        let scalars = Array(line.unicodeScalars)
        var tokens: [Range<Int>] = []
        var index = 0
        while index < scalars.count {
            guard !scalars[index].properties.isWhitespace else {
                index += 1
                continue
            }
            let start = index
            while index < scalars.count, !scalars[index].properties.isWhitespace {
                guard let end = endOfUnit(in: scalars, from: index) else { return nil }
                index = end
            }
            tokens.append(start..<index)
        }
        guard tokens.count >= 2,
              let group = tokens.last,
              scalars[group.lowerBound] == "(",
              endOfUnit(in: scalars, from: group.lowerBound) == group.upperBound,
              String(String.UnicodeScalarView(scalars[tokens[tokens.count - 2]])).uppercased() == "CHECK"
        else { return nil }
        return String(String.UnicodeScalarView(scalars[(group.lowerBound + 1)..<(group.upperBound - 1)]))
    }

    /// The clause as a `CHANGE` restates it: only a quoted identifier is renamed, never a literal such as a JSON path.
    static func restated(_ clause: String?, renaming oldName: String, to newName: String) -> String? {
        guard let clause = clause?.nilIfEmpty else { return nil }
        guard oldName != newName else { return clause }
        let scalars = Array(clause.unicodeScalars)
        var text = String.UnicodeScalarView()
        var copied = 0
        for identifier in quotedIdentifiers(in: scalars) where namesColumn(identifier.name, oldName) {
            text.append(contentsOf: scalars[copied..<identifier.range.lowerBound])
            text.append(contentsOf: quoted(newName, with: identifier.quote).unicodeScalars)
            copied = identifier.range.upperBound
        }
        text.append(contentsOf: scalars[copied...])
        return String(text)
    }

    /// The app writes one `ALTER` per column change, and a rename rewrites every clause naming the column,
    /// so a restated clause still holding another renamed column's old name fails with ERROR 1054 once
    /// that rename has run.
    static func renameRefusal(operations: [PluginSchemaOperation]) -> String? {
        let modifications = operations.compactMap { operation -> (old: PluginColumnDefinition, new: PluginColumnDefinition)? in
            guard case .modifyColumn(let old, let new) = operation else { return nil }
            return (old, new)
        }
        let renamed = modifications.filter { $0.old.name != $0.new.name }.map { $0.old.name }
        for modification in modifications {
            guard let clause = restated(
                modification.new.columnCheck, renaming: modification.old.name, to: modification.new.name
            ) else { continue }
            let identifiers = quotedIdentifiers(in: Array(clause.unicodeScalars)).map(\.name)
            let named = renamed.first { name in
                name != modification.old.name && identifiers.contains { namesColumn($0, name) }
            }
            guard let named else { continue }
            return String(
                format: String(
                    localized: "The CHECK on column %@ names column %@, which this save renames. Save the rename on its own first."
                ),
                modification.new.name,
                named
            )
        }
        return nil
    }

    private static let identifierQuotes: [Unicode.Scalar] = ["`", "\""]

    private struct QuotedIdentifier {
        let quote: Unicode.Scalar
        let name: String
        let range: Range<Int>
    }

    /// Column names compare without regard to case on MariaDB.
    private static func namesColumn(_ identifier: String, _ column: String) -> Bool {
        identifier.caseInsensitiveCompare(column) == .orderedSame
    }

    private static func quoted(_ name: String, with quote: Unicode.Scalar) -> String {
        SQLQuoting.identifier(name, quote: quote == "`" ? .backtick : .doubleQuote)
    }

    /// Scalars, not Characters: a combining mark after a quote would hide it inside one grapheme.
    private static func quotedIdentifiers(in scalars: [Unicode.Scalar]) -> [QuotedIdentifier] {
        var found: [QuotedIdentifier] = []
        var index = 0
        while index < scalars.count {
            let scalar = scalars[index]
            if scalar == "'" {
                index = endOfStringLiteral(in: scalars, openingAt: index)
            } else if identifierQuotes.contains(scalar) {
                guard let identifier = quotedIdentifier(in: scalars, openingAt: index) else { break }
                found.append(identifier)
                index = identifier.range.upperBound
            } else {
                index += 1
            }
        }
        return found
    }

    /// MariaDB prints a literal in single quotes, escaping a quote inside it as `''` or `\'`.
    private static func endOfStringLiteral(in scalars: [Unicode.Scalar], openingAt start: Int) -> Int {
        var index = start + 1
        while index < scalars.count {
            switch scalars[index] {
            case "\\":
                index += 2
            case "'":
                guard index + 1 < scalars.count, scalars[index + 1] == "'" else { return index + 1 }
                index += 2
            default:
                index += 1
            }
        }
        return scalars.count
    }

    /// Nil for an identifier the clause never closes, which leaves the rest of it as read.
    private static func quotedIdentifier(in scalars: [Unicode.Scalar], openingAt start: Int) -> QuotedIdentifier? {
        let quote = scalars[start]
        var name = String.UnicodeScalarView()
        var index = start + 1
        while index < scalars.count {
            guard scalars[index] == quote else {
                name.append(scalars[index])
                index += 1
                continue
            }
            guard index + 1 < scalars.count, scalars[index + 1] == quote else {
                return QuotedIdentifier(quote: quote, name: String(name), range: start..<(index + 1))
            }
            name.append(quote)
            index += 2
        }
        return nil
    }

    // Nil for a quoted name or a group the line never closes.
    private static func endOfUnit(in scalars: [Unicode.Scalar], from start: Int) -> Int? {
        switch scalars[start] {
        case "'":
            return endOfStringLiteral(in: scalars, openingAt: start)
        case "`", "\"":
            return quotedIdentifier(in: scalars, openingAt: start)?.range.upperBound
        case "(":
            var depth = 0
            var index = start
            while index < scalars.count {
                switch scalars[index] {
                case "'", "`", "\"":
                    guard let end = endOfUnit(in: scalars, from: index) else { return nil }
                    index = end
                    continue
                case "(":
                    depth += 1
                case ")":
                    depth -= 1
                    if depth == 0 { return index + 1 }
                default:
                    break
                }
                index += 1
            }
            return nil
        default:
            return start + 1
        }
    }

    /// `SHOW CREATE TABLE` prints each column on a line of its own, two spaces in, with line breaks inside
    /// strings escaped.
    private static func columnLine(_ column: String, in createTable: String) -> Substring? {
        for printed in printedNames(column) {
            guard let head = createTable.range(of: "\n  \(printed) ") else { continue }
            let line = createTable[head.lowerBound...].dropFirst(3).prefix { $0 != "\n" }
            return line.hasSuffix(",") ? line.dropLast() : line
        }
        return nil
    }
}

internal extension MySQLPluginDriver {
    func reviewSchemaChange(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation]
    ) async throws -> PluginSchemaChangeReview {
        guard flavor.isMariaDB else { return PluginSchemaChangeReview() }
        return PluginSchemaChangeReview(refusal: MySQLColumnChecks.renameRefusal(operations: operations))
    }

    /// Each column's own check, by column name. Empty off MariaDB, before its catalog has `LEVEL`, and when
    /// the catalog refuses: the columns then read as they did before checks were read at all.
    func mariadbColumnChecks(
        table: String,
        schema: String?,
        columns: [String],
        knownClauses: [String]? = nil
    ) async throws -> [String: String] {
        if knownClauses?.isEmpty == true { return [:] }
        let identity = bannerAndFlavor
        guard identity.flavor.isMariaDB,
              MySQLCheckConstraints.source(banner: identity.banner, flavor: identity.flavor) == .informationSchema,
              catalogVisibility.visibility(of: effectiveSchema(schema)) != .blind
        else { return [:] }
        if knownClauses == nil {
            guard try await catalogHasColumn(.checkConstraintLevel),
                  await !resolvesToTemporaryTable(table, schema: schema)
            else { return [:] }
        }
        do {
            let clauses: [String]
            if let knownClauses {
                clauses = knownClauses
            } else {
                let result = try await execute(
                    ownStatement: MySQLColumnChecks.clausesQuery(schema: effectiveSchema(schema), table: table)
                )
                clauses = result.rows.compactMap { $0[safe: 0]?.asText }
            }
            guard !clauses.isEmpty else { return [:] }
            let ddl = try await execute(query: "SHOW CREATE TABLE \(qualifiedName(table, schema: schema))")
            guard let createTable = ddl.rows.first?[safe: 1]?.asText else { return [:] }
            return MySQLColumnChecks.ownChecks(columns: columns, createTable: createTable)
        } catch let error as MariaDBPluginError
            where MySQLCatalogVisibilityRule.settlesBlindness(code: error.code) {
            Self.logger.warning(
                "column check read refused code=\(error.code, privacy: .public) message=\(error.message)"
            )
            return [:]
        }
    }
}

internal extension PluginColumnInfo {
    func withColumnCheck(_ columnCheck: String?) -> PluginColumnInfo {
        var column = PluginColumnInfo(
            name: name,
            dataType: dataType,
            isNullable: isNullable,
            isPrimaryKey: isPrimaryKey,
            defaultValue: defaultValue,
            extra: extra,
            charset: charset,
            collation: collation,
            comment: comment,
            identityKind: identityKind,
            isGenerated: isGenerated,
            // ENUM and SET values win; otherwise a check of this column against a list of strings gives the picker.
            allowedValues: allowedValues ?? columnCheck.flatMap { MySQLCheckValueList.values(ofCheck: $0, on: name) },
            generationExpression: generationExpression,
            generationKind: generationKind,
            ddlSpelling: ddlSpelling,
            ddlDefault: ddlDefault,
            ddlGenerationExpression: ddlGenerationExpression,
            ddlCollation: ddlCollation,
            classificationTypeName: classificationTypeName,
            columnCheck: columnCheck
        )
        column.isInvisible = isInvisible
        return column
    }
}
