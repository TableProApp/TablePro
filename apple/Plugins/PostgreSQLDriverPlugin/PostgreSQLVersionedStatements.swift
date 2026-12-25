//
//  PostgreSQLVersionedStatements.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import TableProSQLGrammar

nonisolated internal struct PostgreSQLSessionFacts: Sendable, Equatable {
    static let probeQuery = "SELECT pg_catalog.current_database(), pg_catalog.current_setting('server_version_num')"
    static let unknown = PostgreSQLSessionFacts(database: nil, serverVersion: nil)

    let database: String?
    let serverVersion: Int32?

    init(database: String?, serverVersion: Int32?) {
        self.database = database
        self.serverVersion = serverVersion
    }

    init(probeRow row: [String?]) {
        let database = row.first.flatMap { $0 }.flatMap { $0.isEmpty ? nil : $0 }
        let versionText = row.count > 1 ? row[1]?.trimmingCharacters(in: .whitespaces) : nil
        let version = versionText.flatMap { Int32($0) }.flatMap { $0 > 0 ? $0 : nil }
        self.init(database: database, serverVersion: version)
    }

    func resolvedServerVersion(reported: Int32) -> Int32 {
        guard reported <= 0 else { return reported }
        return serverVersion ?? 0
    }
}

nonisolated internal enum PostgreSQLVersionedStatements {
    static let mySQLOnlyIndexTypes: Set<String> = ["FULLTEXT", "SPATIAL"]

    static func createSchema(_ name: String, capabilities: PostgreSQLCapabilities) -> String {
        let identifier = PostgreSQLObjectQueries.quoteIdentifier(name)
        guard !capabilities.hasCreateSchemaIfNotExists else {
            return "CREATE SCHEMA IF NOT EXISTS \(identifier)"
        }
        let nameLiteral = PostgreSQLObjectQueries.quoteLiteral(name)
        let createLiteral = PostgreSQLObjectQueries.quoteLiteral("CREATE SCHEMA \(identifier)")
        let body = "BEGIN IF NOT EXISTS (SELECT 1 FROM pg_catalog.pg_namespace WHERE nspname OPERATOR(pg_catalog.=) \(nameLiteral)) "
            + "THEN EXECUTE \(createLiteral); END IF; END"
        let tag = dollarQuoteTag(avoiding: body)
        return "DO \(tag) \(body) \(tag)"
    }

    static func reindex(verbose: Bool, capabilities: PostgreSQLCapabilities) -> String {
        verbose && capabilities.hasReindexOptions ? "REINDEX (VERBOSE)" : "REINDEX"
    }

    static func reindexDatabase(
        currentDatabase: String?,
        verbose: Bool,
        capabilities: PostgreSQLCapabilities
    ) -> String? {
        let keyword = reindex(verbose: verbose, capabilities: capabilities)
        guard !capabilities.hasUnnamedReindexDatabase else { return "\(keyword) DATABASE CONCURRENTLY" }
        guard let currentDatabase, !currentDatabase.isEmpty else { return nil }
        let identifier = PostgreSQLObjectQueries.quoteIdentifier(currentDatabase)
        guard capabilities.hasReindexConcurrently else { return "\(keyword) DATABASE \(identifier)" }
        return "\(keyword) DATABASE CONCURRENTLY \(identifier)"
    }

    static func triggerTemplate(
        qualifiedTable: String,
        qualifiedFunction: String,
        capabilities: PostgreSQLCapabilities
    ) -> String {
        let trigger = PostgreSQLObjectQueries.quoteIdentifier("trigger_name")
        let executeKeyword = capabilities.hasExecuteFunctionTriggerSyntax ? "EXECUTE FUNCTION" : "EXECUTE PROCEDURE"
        let createKeyword = capabilities.hasCreateOrReplaceTrigger ? "CREATE OR REPLACE TRIGGER" : "CREATE TRIGGER"
        return """
            CREATE OR REPLACE FUNCTION \(qualifiedFunction)()
            RETURNS trigger
            LANGUAGE plpgsql
            AS $function$
            BEGIN
                -- NEW.updated_at := now();
                RETURN NEW;
            END;
            $function$;

            \(createKeyword) \(trigger)
                BEFORE INSERT ON \(qualifiedTable)
                FOR EACH ROW
                \(executeKeyword) \(qualifiedFunction)();
            """
    }

    static func editableTriggerDefinition(
        functionDefinition: String,
        triggerDefinition: String,
        dropStatement: String?,
        capabilities: PostgreSQLCapabilities
    ) -> String {
        guard capabilities.hasCreateOrReplaceTrigger else {
            return "\(functionDefinition);\n\n\(triggerDefinition);"
        }
        guard triggerDefinition.range(of: "CREATE CONSTRAINT TRIGGER", options: .caseInsensitive) == nil else {
            return "\(functionDefinition);\n\n\(dropStatement ?? "");\n\(triggerDefinition);"
        }
        let replaceable = triggerDefinition.replacingOccurrences(
            of: "CREATE TRIGGER ",
            with: "CREATE OR REPLACE TRIGGER "
        )
        return "\(functionDefinition);\n\n\(replaceable);"
    }

    static func renameConstraint(
        qualifiedTable: String,
        from oldName: String,
        to newName: String,
        capabilities: PostgreSQLCapabilities
    ) -> String? {
        guard capabilities.hasRenameConstraint, !oldName.isEmpty, !newName.isEmpty else { return nil }
        return "ALTER TABLE \(qualifiedTable) RENAME CONSTRAINT "
            + "\(PostgreSQLObjectQueries.quoteIdentifier(oldName)) TO \(PostgreSQLObjectQueries.quoteIdentifier(newName))"
    }

    static func copyRows(
        into qualifiedTable: String,
        from stagingTable: String,
        columnList: String,
        capabilities: PostgreSQLCapabilities
    ) -> String {
        let overriding = capabilities.hasIdentityColumns ? " OVERRIDING SYSTEM VALUE" : ""
        return "INSERT INTO \(qualifiedTable) (\(columnList))\(overriding) SELECT \(columnList) FROM \(stagingTable)"
    }

    static func refusal(for operation: PluginSchemaOperation, capabilities: PostgreSQLCapabilities) -> String? {
        switch operation {
        case .addColumn(let column):
            return columnRefusal(column, capabilities: capabilities)
        case .addIndex(let index):
            return indexRefusal(index, capabilities: capabilities)
        case .renameCheckConstraint:
            guard !capabilities.hasRenameConstraint else { return nil }
            return String(localized: "Renaming a check constraint needs PostgreSQL 9.2 or later.")
        case .modifyColumn(let old, let new):
            return identityRemovalRefusal(old: old, new: new)
                ?? identityAdditionRefusal(old: old, new: new, capabilities: capabilities)
                ?? autoIncrementRefusal(old: old, new: new, capabilities: capabilities)
                ?? generationChangeRefusal(old: old, new: new, capabilities: capabilities)
        @unknown default:
            return nil
        }
    }

    static func refusal(for definition: PluginCreateTableDefinition, capabilities: PostgreSQLCapabilities) -> String? {
        let operations = definition.columns.map(PluginSchemaOperation.addColumn)
            + definition.indexes.map(PluginSchemaOperation.addIndex)
        return operations.lazy.compactMap { refusal(for: $0, capabilities: capabilities) }.first
    }

    // DROP IDENTITY drops the identity's sequence, which a default written as the serial it was reads by name.
    static func identityRemovalRefusal(old: PluginColumnDefinition, new: PluginColumnDefinition) -> String? {
        guard PostgreSQLColumnClauses.identityRemoval(old: old, new: new) != nil,
              let newDefault = PostgreSQLColumnClauses.defaultExpression(for: new),
              callsNextval(newDefault)
        else { return nil }
        return String(
            format: String(localized: """
                Column %@ would lose its identity, which drops the identity's sequence, while its new default reads a \
                sequence. Change it in SQL instead.
                """),
            new.name
        )
    }

    // A call is the name `nextval`, bare, quoted or schema-qualified, followed by `(` past any comment. The word in a
    // literal, or inside a longer name, reads no sequence. A quoted name is case-sensitive, so only `"nextval"` counts.
    // Every reading of the backslash setting is tried, since the refusal is the safe answer when one finds a call.
    static func callsNextval(_ expression: String) -> Bool {
        SQLLexicalReadings.resolve(databaseTypeId: "PostgreSQL", declared: nil, session: nil).all.contains { grammar in
            callsNextval(expression as NSString, grammar: grammar)
        }
    }

    private static func callsNextval(_ expression: NSString, grammar: SQLLexicalGrammar) -> Bool {
        var remaining = expression
        while remaining.length > 0 {
            var cursor = SQLTokenCursor(remaining, grammar: grammar)
            while let token = cursor.next() {
                guard token == .quotedIdentifier("nextval") || namesNextval(token) else { continue }
                if cursor.peek()?.isSymbol(SQLTokenCursor.openParen) == true { return true }
            }
            // The cursor stops at a top-level `;`, which ends no default, so the text past it is read on its own.
            guard cursor.location < remaining.length else { return false }
            remaining = remaining.substring(from: cursor.location + 1) as NSString
        }
        return false
    }

    // The cursor keeps a prefix operator such as `@` on the word after it, which PostgreSQL reads as a call still.
    private static func namesNextval(_ token: SQLTokenCursor.Token) -> Bool {
        guard case .word(let word) = token, word.hasSuffix("NEXTVAL") else { return false }
        return word.utf16.dropLast(7).allSatisfy { !SqlDollarQuote.isIdentifierContinuation($0) }
    }

    // A server before 10, or one whose version was not read, holds no identity column, and the modify would still
    // drop the serial's default.
    static func identityAdditionRefusal(
        old: PluginColumnDefinition,
        new: PluginColumnDefinition,
        capabilities: PostgreSQLCapabilities
    ) -> String? {
        guard !capabilities.hasIdentityColumns,
              PostgreSQLColumnClauses.identityKind(of: old) == nil,
              PostgreSQLColumnClauses.identityChange(old: old, new: new) != nil
        else { return nil }
        return String(
            format: String(localized: "Column %@ would become an identity column, which needs PostgreSQL 10 or later."),
            new.name
        )
    }

    // A column counts by itself as an identity, or through a default that reads a sequence. With neither, no statement
    // carries the change, and the ones for the rest of the edit would drop a serial's default.
    static func autoIncrementRefusal(
        old: PluginColumnDefinition,
        new: PluginColumnDefinition,
        capabilities: PostgreSQLCapabilities
    ) -> String? {
        guard new.autoIncrement, !old.autoIncrement,
              PostgreSQLColumnClauses.identityKind(of: new, hasIdentityColumns: capabilities.hasIdentityColumns) == nil,
              PostgreSQLColumnClauses.defaultExpression(for: new).map(callsNextval) != true
        else { return nil }
        return String(
            format: String(localized: "Auto Increment on %@ cannot be changed, because the column already exists."),
            old.name
        )
    }

    static func generationChangeRefusal(
        old: PluginColumnDefinition,
        new: PluginColumnDefinition,
        capabilities: PostgreSQLCapabilities
    ) -> String? {
        let oldExpression = old.generationExpression?.nilIfEmpty
        let newExpression = new.generationExpression?.nilIfEmpty
        guard oldExpression != newExpression || old.generationKind != new.generationKind else { return nil }
        guard oldExpression != nil, newExpression != nil, old.generationKind == new.generationKind else {
            return String(
                format: String(localized: "How %@ is calculated cannot be changed, because the column already exists."),
                old.name
            )
        }
        guard !capabilities.hasSetGeneratedExpression else { return nil }
        return String(localized: "Changing the expression of a generated column needs PostgreSQL 17 or later.")
    }

    static func columnRefusal(_ column: PluginColumnDefinition, capabilities: PostgreSQLCapabilities) -> String? {
        guard column.isGenerated, !capabilities.hasGeneratedColumns else { return nil }
        return String(
            format: String(localized: "Column %@ is a generated column, which needs PostgreSQL 12 or later."),
            column.name
        )
    }

    static func indexRefusal(_ index: PluginIndexDefinition, capabilities: PostgreSQLCapabilities) -> String? {
        if index.includedColumns?.isEmpty == false, !capabilities.hasCoveringIndexes {
            return String(localized: "INCLUDE columns need PostgreSQL 11 or later.")
        }
        guard let type = index.indexType?.uppercased(), !type.isEmpty else { return nil }
        if mySQLOnlyIndexTypes.contains(type) {
            return String(format: String(localized: "PostgreSQL has no %@ index type."), type)
        }
        if type == "SPGIST", !capabilities.hasSpGistIndexes {
            return String(localized: "SP-GiST indexes need PostgreSQL 9.2 or later.")
        }
        guard type == "BRIN", !capabilities.hasBrinIndexes else { return nil }
        return String(localized: "BRIN indexes need PostgreSQL 9.5 or later.")
    }

    static func unsupportedStructureColumnFields(capabilities: PostgreSQLCapabilities) -> Set<StructureColumnField> {
        capabilities.hasGeneratedColumns ? [] : [.generated, .generationExpression]
    }

    static func unsupportedIndexTypes(capabilities: PostgreSQLCapabilities) -> Set<String> {
        var unsupported = mySQLOnlyIndexTypes
        if !capabilities.hasBrinIndexes {
            unsupported.insert("BRIN")
        }
        if !capabilities.hasSpGistIndexes {
            unsupported.insert("SPGIST")
        }
        return unsupported
    }

    static func roleAttributes(capabilities: PostgreSQLCapabilities) -> Set<PostgreSQLRoleAttribute> {
        Set(PostgreSQLRoleAttribute.allCases.filter { $0 != .bypassrls || capabilities.hasBypassRLS })
    }

    private static func dollarQuoteTag(avoiding body: String) -> String {
        var label = "tablepro"
        while body.range(of: "$\(label)$", options: .literal) != nil {
            label += "_"
        }
        return "$\(label)$"
    }
}
