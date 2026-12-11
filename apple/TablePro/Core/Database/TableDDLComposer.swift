//
//  TableDDLComposer.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar
import TableProSQLQuoting

// Joins a relation's CREATE to the statements a dump runs in other phases (comments before the rows, indexes after),
// so everything that shows one table whole, Copy DDL and the MCP schema tools among them, writes it one way.
internal enum TableDDLComposer {
    // A restore runs this text as is. An engine whose client ends a batch at a GO line gets one after every
    // statement: SQL Server reads everything after a CREATE VIEW in its batch as part of the view (Msg 156).
    internal static func compose(
        tableDDL: String,
        indexDDL: [String],
        commentDDL: [String] = [],
        preamble: String = "",
        ownershipDDL: [String] = [],
        trailingDDL: [String] = [],
        privilegeDDL: [String] = [],
        databaseType: DatabaseType? = nil
    ) -> String {
        // pg_dump's order: the owner right after the CREATE, the grants last.
        let blocks = [ownershipDDL, commentDDL, indexDDL, trailingDDL, privilegeDDL].map(terminated)
        let hasMore = blocks.contains { !$0.isEmpty }

        if let databaseType, databaseType.lexicalGrammar.contains(.batchSeparatorLines), hasMore {
            let script = SQLScriptText(databaseType: databaseType)
            let composed = ([[tableDDL]] + blocks).filter { !$0.isEmpty }.map(script.script).joined(separator: "\n\n")
            return preamble.isEmpty ? composed : "\(preamble)\n\(composed)"
        }

        var composed = preamble.isEmpty ? tableDDL : "\(preamble)\n\(tableDDL)"
        guard hasMore else { return composed }
        if let databaseType {
            composed = SQLScriptText(databaseType: databaseType).endedBySemicolon(composed)
        } else if !composed.hasSuffix(";") {
            composed += ";"
        }
        for block in blocks where !block.isEmpty {
            composed += "\n\n" + block.joined(separator: "\n")
        }
        return composed
    }

    private static func terminated(_ statements: [String]) -> [String] {
        statements
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .map { $0.hasSuffix(";") ? $0 : "\($0);" }
    }

    // The Structure tab, Show DDL and Copy DDL all read here, so they never disagree about one object.
    // Every piece takes the same schema: one container's CREATE TABLE with another's indexes is no real table.
    // `includesAccess` adds the owner and the grants (View > Include Owner and Privileges).
    internal static func fetchDDL(
        for table: String,
        using driver: DatabaseDriver,
        includesDependencies: Bool,
        includesAccess: Bool = false,
        schema: String?
    ) async throws -> String {
        let standalone = includesDependencies
            ? try await driver.fetchStandaloneTableDDL(table: table, schema: schema)
            : (try? await driver.fetchStandaloneTableDDL(table: table, schema: schema)) ?? nil
        let preamble: String
        if !includesDependencies {
            preamble = ""
        } else if let standalone {
            preamble = standalone.before.isEmpty ? "" : terminated(standalone.before).joined(separator: "\n\n") + "\n"
        } else {
            preamble = try await dependencyPreamble(for: table, schema: schema, using: driver)
        }
        let baseDDL = try await driver.fetchTableDDL(table: table, schema: schema)
        let indexDDL = (try? await driver.fetchIndexDDL(table: table, schema: schema)) ?? []
        let commentDDL = (try? await driver.fetchCommentDDL(table: table, schema: schema)) ?? []
        let access = includesAccess ? (try? await driver.fetchTableAccessDDL(table: table, schema: schema)) ?? nil : nil
        return compose(
            tableDDL: baseDDL,
            indexDDL: indexDDL,
            commentDDL: commentDDL,
            preamble: preamble,
            ownershipDDL: access?.ownership ?? [],
            trailingDDL: standalone?.after ?? [],
            privilegeDDL: access?.privileges ?? [],
            databaseType: driver.connection.type
        )
    }

    private static func dependencyPreamble(
        for table: String,
        schema: String?,
        using driver: DatabaseDriver
    ) async throws -> String {
        let sequences = try await driver.fetchDependentSequences(forTable: table, schema: schema)
        let enumTypes = try await driver.fetchDependentTypes(forTable: table, schema: schema)
        var preamble = ""
        for sequence in sequences {
            preamble += sequence.ddl + "\n\n"
        }
        // PostgreSQL with standard_conforming_strings off reads a backslash as an escape.
        let escapes = SQLLexicalResolver.stringEscapes(for: driver.connection.type, session: driver.sessionLexicalState)
        for enumType in enumTypes {
            let quotedLabels = enumType.labels.map { SQLQuoting.stringLiteral($0, escapes: escapes) }
            preamble += "CREATE TYPE \(SQLQuoting.identifier(enumType.name)) AS ENUM (\(quotedLabels.joined(separator: ", ")));\n"
        }
        return preamble
    }
}
