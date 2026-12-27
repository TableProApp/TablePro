//
//  TriggerEditing.swift
//  TablePro
//
//  Orchestrates create / edit / drop of triggers through the execution gate
//  with per-engine transaction wrapping or rollback-buffer semantics.
//

import Combine
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

enum TriggerEditingError: LocalizedError {
    case notConnected
    case dropUnavailable
    case notCreateTrigger
    case definitionUnavailable
    case originalDropped(reason: String, definition: String)
    // `failed` came after the CREATE, which the server kept.
    case savedInPart(reason: String, failed: String)

    var errorDescription: String? {
        switch self {
        case .notConnected: String(localized: "Not connected to database")
        case .dropUnavailable: String(localized: "This database cannot drop triggers")
        case .notCreateTrigger:
            String(
                localized: """
                    The text has no CREATE TRIGGER statement. Saving it would drop the trigger without \
                    creating it again, so nothing was run.
                    """
            )
        case .definitionUnavailable:
            String(
                localized: """
                    The trigger's full definition could not be read, so it could not be restored if the \
                    edit failed. Nothing was run.
                    """
            )
        case let .originalDropped(reason, _):
            String(
                format: String(
                    localized: """
                        The trigger was dropped, the new definition failed, and the original could not be \
                        created again. The trigger no longer exists. Copy the original definition to \
                        recreate it. Error: %@
                        """
                ),
                reason
            )
        case let .savedInPart(reason, failed):
            String(
                format: Self.disablesTrigger(failed)
                    ? String(localized: "The trigger was saved but not disabled, so it runs now. Error: %@")
                    : String(localized: "The trigger was saved, but a statement after it failed. Error: %@"),
                reason
            )
        }
    }

    private static func disablesTrigger(_ statement: String) -> Bool {
        let words = statement.split(whereSeparator: \.isWhitespace).map { $0.uppercased() }
        return words.starts(with: ["ALTER", "TRIGGER"]) && words.last == "DISABLE"
    }

    var savedTheTrigger: Bool {
        if case .savedInPart = self { return true }
        return false
    }

    var droppedDefinition: String? {
        if case let .originalDropped(_, definition) = self { return definition }
        return nil
    }
}

enum TriggerStatementShape {
    private static let objectKinds: Set<String> = [
        "TRIGGER", "TABLE", "VIEW", "PROCEDURE", "FUNCTION", "INDEX", "EVENT", "DATABASE", "SCHEMA",
        "SEQUENCE", "TYPE", "ROLE", "USER", "PACKAGE"
    ]
    private static let headerReach = 8

    static func createsTrigger(_ sql: String, databaseType: DatabaseType) -> Bool {
        let code = SQLCodeProjection.code(
            of: sql,
            grammar: databaseType.lexicalGrammar,
            revealingExecutableComments: true
        )
        let words = code
            .split { !($0.isLetter || $0.isNumber || $0 == "_") }
            .map { $0.uppercased() }
            .filter { word in !word.allSatisfy(\.isNumber) }
        for (index, word) in words.enumerated() where word == "CREATE" {
            let header = words[(index + 1)...].prefix(headerReach)
            if header.first(where: { objectKinds.contains($0) }) == "TRIGGER" { return true }
        }
        return false
    }

    // The timing and events of a trigger text not yet on the server, for its row in the list.
    static func timing(in sql: String) -> String {
        let words = headerWords(sql)
        if let index = words.firstIndex(of: "INSTEAD"), words.indices.contains(index + 1), words[index + 1] == "OF" {
            return "INSTEAD OF"
        }
        if let timing = words.first(where: { $0 == "BEFORE" || $0 == "AFTER" }) { return timing }
        return words.contains("FOR") ? "AFTER" : ""
    }

    static func events(in sql: String) -> String {
        let events: Set<String> = ["INSERT", "UPDATE", "DELETE", "TRUNCATE"]
        var seen: [String] = []
        for word in headerWords(sql) where events.contains(word) && !seen.contains(word) {
            seen.append(word)
        }
        return seen.joined(separator: ", ")
    }

    // The name after CREATE [OR REPLACE] [CONSTRAINT] TRIGGER [IF NOT EXISTS], unquoted and without its schema.
    static func name(in sql: String) -> String? {
        guard let header = header(in: sql), let raw = header.first(where: { !nameModifiers.contains($0.uppercased()) })
        else { return nil }
        let last = qualifiedParts(raw).last ?? raw
        let name = unquoted(last)
        return name.isEmpty ? nil : name
    }

    private static let createModifiers: Set<String> = [
        "OR", "REPLACE", "ALTER", "CONSTRAINT", "TEMP", "TEMPORARY", "DEFINER", "CURRENT_USER", "="
    ]
    private static let nameModifiers: Set<String> = ["IF", "NOT", "EXISTS"]
    // Where a trigger's header ends and its body or options begin; SQL Server names the table before the timing.
    private static let headerEnds: Set<String> = [
        "AS", "BEGIN", "EXECUTE", "WHEN", "REFERENCING", "FOLLOWS", "PRECEDES", "DECLARE", "WITH"
    ]

    // OR REPLACE, CONSTRAINT and a MySQL definer in any spelling: DEFINER=CURRENT_USER, DEFINER = 'root'@'%'.
    private static func isCreateModifier(_ token: String) -> Bool {
        let upper = token.uppercased()
        return createModifiers.contains(upper) || upper.hasPrefix("DEFINER") || token.hasPrefix("=")
            || token.hasPrefix("`") || token.contains("@")
    }

    // The tokens after the CREATE ... TRIGGER keywords, up to ON, so a function's RETURNS trigger before it and a body
    // after it never count.
    private static func header(in sql: String) -> [String]? {
        let tokens = tokenize(sql)
        for (index, token) in tokens.enumerated() where token.uppercased() == "CREATE" {
            var cursor = index + 1
            while cursor < tokens.count, isCreateModifier(tokens[cursor]) {
                cursor += 1
            }
            guard cursor < tokens.count, tokens[cursor].uppercased() == "TRIGGER" else { continue }
            let rest = Array(tokens[(cursor + 1)...])
            let end = rest.indices.first { position in
                let word = rest[position].uppercased()
                // SQL Server's FOR INSERT is a timing; FOR EACH ROW starts the options.
                if word == "FOR" { return rest.indices.contains(position + 1) && rest[position + 1].uppercased() == "EACH" }
                return headerEnds.contains(word)
            } ?? rest.endIndex
            return Array(rest[..<end])
        }
        return nil
    }

    private static func headerWords(_ sql: String) -> [String] {
        (header(in: sql) ?? []).map { $0.uppercased() }
    }

    // Words and quoted identifiers, with comments and string literals left out.
    private static func tokenize(_ sql: String) -> [String] {
        var tokens: [String] = []
        var current = ""
        let iterator = Array(sql)
        var index = 0
        func flush() {
            if !current.isEmpty { tokens.append(current) }
            current = ""
        }
        while index < iterator.count {
            let char = iterator[index]
            let next: Character? = index + 1 < iterator.count ? iterator[index + 1] : nil
            if char == "-", next == "-" {
                flush()
                while index < iterator.count, iterator[index] != "\n" { index += 1 }
                continue
            }
            if char == "/", next == "*" {
                flush()
                index += 2
                while index + 1 < iterator.count, !(iterator[index] == "*" && iterator[index + 1] == "/") { index += 1 }
                index += 2
                continue
            }
            if char == "'" {
                flush()
                index += 1
                while index < iterator.count, iterator[index] != "'" { index += 1 }
                index += 1
                continue
            }
            if char == "\"" || char == "`" || char == "[" {
                let close: Character = char == "[" ? "]" : char
                current.append(char)
                index += 1
                // A doubled closing quote is one quote of the name: [a]] b] is "a] b".
                while index < iterator.count {
                    if iterator[index] == close {
                        guard index + 1 < iterator.count, iterator[index + 1] == close else { break }
                        current.append(close)
                        index += 1
                    }
                    current.append(iterator[index])
                    index += 1
                }
                if index < iterator.count { current.append(close) }
                index += 1
                continue
            }
            if char.isWhitespace || char == "(" || char == ")" || char == ";" || char == "," {
                flush()
                index += 1
                continue
            }
            current.append(char)
            index += 1
        }
        flush()
        return tokens
    }

    // "public"."orders" is two parts; a dot inside quotes is part of the name.
    private static func qualifiedParts(_ token: String) -> [String] {
        var parts: [String] = []
        var current = ""
        var quote: Character?
        let chars = Array(token)
        var index = 0
        while index < chars.count {
            let char = chars[index]
            index += 1
            if let open = quote {
                current.append(char)
                let close: Character = open == "[" ? "]" : open
                guard char == close else { continue }
                if index < chars.count, chars[index] == close {
                    current.append(close)
                    index += 1
                } else {
                    quote = nil
                }
            } else if char == "\"" || char == "`" || char == "[" {
                quote = char
                current.append(char)
            } else if char == "." {
                parts.append(current)
                current = ""
            } else {
                current.append(char)
            }
        }
        parts.append(current)
        return parts
    }

    // A doubled quote inside is one quote of the name: "a""b" is a"b.
    private static func unquoted(_ part: String) -> String {
        guard let first = part.first, let last = part.last, part.count >= 2 else { return part }
        let inner = String(part.dropFirst().dropLast())
        switch (first, last) {
        case ("\"", "\""): return inner.replacingOccurrences(of: "\"\"", with: "\"", options: .literal)
        case ("`", "`"): return inner.replacingOccurrences(of: "``", with: "`", options: .literal)
        case ("[", "]"): return inner.replacingOccurrences(of: "]]", with: "]", options: .literal)
        default: return part
        }
    }
}

struct TriggerApplyPlan: Equatable, Sendable {
    let strategy: TriggerApplyStrategy
    let dropSQL: String?

    var dropsFirst: Bool {
        switch strategy {
        case .transactional(let dropFirst): dropFirst
        case .dropThenCreate: true
        case .direct: false
        }
    }

    // What the gate previews, in the order they run.
    func gatedStatements(for statements: [String]) -> [String] {
        guard dropsFirst, let dropSQL else { return statements.count > 1 ? statements : [] }
        return [dropSQL] + statements
    }
}

enum TriggerApplyStrategy: Equatable {
    case transactional(dropFirst: Bool)
    case dropThenCreate
    case direct

    static func resolve(isEdit: Bool, usesReplace: Bool, transactionalDDL: Bool) -> TriggerApplyStrategy {
        let dropFirst = isEdit && !usesReplace
        if transactionalDDL {
            return .transactional(dropFirst: dropFirst)
        }
        return dropFirst ? .dropThenCreate : .direct
    }
}

@MainActor
enum TriggerEditing {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "TriggerEditing")

    // On the schema change route: a BEGIN on the session driver would join a query tab's open transaction.
    static func apply(
        scope: DatabaseScope,
        connection: DatabaseConnection,
        tableName: String,
        sql: String,
        isEdit: Bool,
        originalName: String?,
        originalDefinition: String?,
        gate: any ExecutionGate = ExecutionGateProvider.shared,
        holdConfirmation: SchemaChangeHoldConfirmation = DatabaseManager.confirmSchemaChangeBesideHold
    ) async throws {
        let schema = scope.schema
        let plan = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            TriggerApplyPlan(
                strategy: TriggerApplyStrategy.resolve(
                    isEdit: isEdit,
                    usesReplace: driver.triggerEditUsesReplace,
                    transactionalDDL: driver.supportsTransactionalDDL
                ),
                dropSQL: originalName.flatMap { driver.generateDropTriggerSQL(name: $0, table: tableName, schema: schema) }
            )
        }
        let restore = try restoreDefinition(
            for: plan, sql: sql, originalDefinition: originalDefinition, databaseType: connection.type
        )

        let statements = Self.statements(in: sql, databaseType: connection.type)
        let decision = await gate.authorize(
            OperationRequest(
                connectionId: connection.id,
                databaseType: connection.type,
                sql: sql,
                kind: .schemaMutation,
                caller: .userInterface,
                capabilities: .interactiveUser,
                operationDescription: isEdit
                    ? String(localized: "Edit Trigger")
                    : String(localized: "Create Trigger"),
                statements: plan.gatedStatements(for: statements)
            )
        )
        if let denial = decision.denialError { throw denial }
        let route = DatabaseManager.shared.schemaChangeRoute(for: scope)
        try await DatabaseManager.shared.confirmSchemaChange(
            on: route, connectionId: connection.id, confirmation: holdConfirmation
        )
        let isPooled = route.isPooled

        let startedAt = Date()
        defer {
            CatalogChangeService.shared.record(
                .changed(CatalogChange(connectionId: connection.id, database: scope.database, kinds: .triggers))
            )
        }
        do {
            try await withSchemaChangeDriver(scope: scope, route: route) { driver in
                switch plan.strategy {
                case let .transactional(dropFirst):
                    let wraps = await DatabaseManager.wrapsSchemaChange(
                        on: driver, isPooled: isPooled, checksTransactionalDDL: false
                    )
                    try await runInTransaction(
                        driver: driver, dropSQL: dropFirst ? plan.dropSQL : nil, sql: sql, wraps: wraps
                    )
                case .dropThenCreate:
                    guard let dropSQL = plan.dropSQL, let restore else { throw TriggerEditingError.dropUnavailable }
                    try await runDropThenCreate(driver: driver, dropSQL: dropSQL, sql: sql, rollback: restore)
                case .direct:
                    try await runInOrder(statements, on: driver)
                }
            }
        } catch let error as TriggerEditingError {
            if error.droppedDefinition != nil || error.savedTheTrigger {
                AppCommands.shared.objectChanged.send(
                    DatabaseObjectChange(connectionId: connection.id, scope: scope, name: tableName, kind: .structure)
                )
            }
            throw error
        }

        if plan.dropsFirst, let dropSQL = plan.dropSQL {
            await recordHistory(dropSQL, scope: scope, connection: connection, executionTime: 0)
        }
        let executionTime = Date().timeIntervalSince(startedAt)
        for (index, statement) in statements.enumerated() {
            await recordHistory(
                statement, scope: scope, connection: connection, executionTime: index == 0 ? executionTime : 0
            )
        }
        AppCommands.shared.objectChanged.send(
            DatabaseObjectChange(connectionId: connection.id, scope: scope, name: tableName, kind: .structure)
        )
    }

    // An Oracle call takes one statement, and a disabled trigger's definition is two: the CREATE and an ALTER TRIGGER.
    nonisolated static func statements(in sql: String, databaseType: DatabaseType) -> [String] {
        guard databaseType == .oracle else { return [sql] }
        let statements = SQLScriptText(databaseType: databaseType).sendableStatements(sql)
        return statements.isEmpty ? [sql] : statements
    }

    static func runInOrder(_ statements: [String], on driver: DatabaseDriver) async throws {
        var saved = false
        var compileErrors: (any Error)?
        for statement in statements {
            let creates = TriggerStatementShape.createsTrigger(statement, databaseType: driver.connection.type)
            do {
                _ = try await driver.execute(query: statement)
            } catch where creates && (error as? any PluginDriverError)?.statementRanOnServer == true {
                // The server keeps a trigger with compile errors and enables it, and it then refuses every row change.
                compileErrors = error
            } catch where saved && !(error is CancellationError) {
                logger.error("The trigger was saved and a statement after it failed: \(error.publicLogShape, privacy: .public)")
                let reasons = [compileErrors, error].compactMap { $0?.localizedDescription }
                throw TriggerEditingError.savedInPart(reason: reasons.joined(separator: "\n"), failed: statement)
            }
            saved = saved || creates
        }
        if let compileErrors { throw compileErrors }
    }

    // Refuses, before the gate and before any statement, an edit that would drop the trigger and leave nothing.
    nonisolated static func restoreDefinition(
        for plan: TriggerApplyPlan,
        sql: String,
        originalDefinition: String?,
        databaseType: DatabaseType
    ) throws -> String? {
        guard plan.dropsFirst else { return nil }
        guard plan.dropSQL != nil else { throw TriggerEditingError.dropUnavailable }
        guard TriggerStatementShape.createsTrigger(sql, databaseType: databaseType) else {
            throw TriggerEditingError.notCreateTrigger
        }
        guard plan.strategy == .dropThenCreate else { return nil }
        guard let originalDefinition,
              TriggerStatementShape.createsTrigger(originalDefinition, databaseType: databaseType)
        else {
            throw TriggerEditingError.definitionUnavailable
        }
        return originalDefinition
    }

    static func drop(
        scope: DatabaseScope,
        connection: DatabaseConnection,
        tableName: String,
        name: String,
        gate: any ExecutionGate = ExecutionGateProvider.shared
    ) async throws {
        // Built in the scope that runs it: the session driver may qualify the DDL with another database.
        let schema = scope.schema
        let generated = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            driver.generateDropTriggerSQL(name: name, table: tableName, schema: schema)
        }
        guard let dropSQL = generated else {
            throw TriggerEditingError.dropUnavailable
        }

        let decision = await gate.authorize(
            OperationRequest(
                connectionId: connection.id,
                databaseType: connection.type,
                sql: dropSQL,
                kind: .destructiveQuery,
                caller: .userInterface,
                capabilities: .interactiveUser,
                operationDescription: String(localized: "Drop Trigger")
            )
        )
        if let denial = decision.denialError { throw denial }

        let startedAt = Date()
        try await withSchemaChangeDriver(scope: scope) { driver in
            _ = try await driver.execute(query: dropSQL)
        }
        await recordHistory(dropSQL, scope: scope, connection: connection, executionTime: Date().timeIntervalSince(startedAt))
        AppCommands.shared.objectChanged.send(
            DatabaseObjectChange(connectionId: connection.id, scope: scope, name: tableName, kind: .structure)
        )
        CatalogChangeService.shared.record(
            .changed(CatalogChange(connectionId: connection.id, database: scope.database, kinds: .triggers))
        )
    }

    private static func withSchemaChangeDriver(
        scope: DatabaseScope,
        route: ScopedDriverRoute? = nil,
        _ body: @Sendable @escaping (DatabaseDriver) async throws -> Void
    ) async throws {
        try await DatabaseManager.shared.withScopedDriver(
            scope: scope,
            route: route ?? DatabaseManager.shared.schemaChangeRoute(for: scope),
            cancellation: .protectedWrite,
            body
        )
    }

    // Unwrapped, the edit joins the transaction the session holds and is taken back with it.
    static func runInTransaction(driver: DatabaseDriver, dropSQL: String?, sql: String, wraps: Bool = true) async throws {
        guard wraps else {
            if let dropSQL { _ = try await driver.execute(query: dropSQL) }
            _ = try await driver.execute(query: sql)
            return
        }
        // A refused ROLLBACK would leave the old trigger dropped inside a transaction the next lease inherits.
        let transaction = try await AppWriteTransaction.begin(
            on: .host(driver, supportsTransactions: true), commitMode: .automatic
        )
        do {
            if let dropSQL { _ = try await driver.execute(query: dropSQL) }
            _ = try await driver.execute(query: sql)
        } catch {
            throw await transaction.rollback().error(after: error)
        }
        try await transaction.commit().check()
    }

    static func runDropThenCreate(driver: DatabaseDriver, dropSQL: String, sql: String, rollback: String) async throws {
        _ = try await driver.execute(query: dropSQL)
        do {
            _ = try await driver.execute(query: sql)
        } catch {
            do {
                _ = try await driver.execute(query: rollback)
                logger.error("Trigger edit failed; restored original definition: \(error.publicLogShape, privacy: .public)")
            } catch let rollbackError {
                logger.error(
                    """
                    Trigger edit failed and rollback failed, trigger is missing: \
                    edit=\(error.publicLogShape, privacy: .public) \
                    rollback=\(rollbackError.publicLogShape, privacy: .public)
                    """
                )
                throw TriggerEditingError.originalDropped(reason: error.localizedDescription, definition: rollback)
            }
            throw error
        }
    }

    private static func recordHistory(
        _ sql: String,
        scope: DatabaseScope,
        connection: DatabaseConnection,
        executionTime: TimeInterval
    ) async {
        await DatabaseManager.shared.historyRecorder.record(
            QueryHistoryRecordRequest(
                query: sql,
                connectionId: connection.id,
                databaseName: scope.database,
                databaseType: connection.type,
                schemaName: scope.schema,
                source: .structureDDL,
                executionTime: executionTime,
                rowCount: -1,
                wasSuccessful: true
            )
        )
    }
}
