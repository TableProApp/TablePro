//
//  SourceObjectSyncBuilder.swift
//  TablePro
//
//  Statements for the objects whose definition is SQL text.
//
//  The source's own definition is the statement. What the builder decides is how
//  to get from the target's current definition to that one, which for a view or
//  a routine means dropping what is there and running the source's text. The one
//  part it writes itself is a materialized view's indexes, where the engine's
//  structure matrix says that kind takes them: the text does not carry them, so
//  a view dropped and created again from it comes back without any.
//
//  `CREATE OR REPLACE` is not written here, because the engines spell it
//  differently and several do not accept it for a signature change. The one exception is a definition the source already wrote
//  as `CREATE OR REPLACE`, on a target whose driver says that replaces the
//  object in place: there the DROP is what would lose the object when the new
//  definition fails, so it is left out.
//

import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

internal struct SourceObjectSyncBuilder {
    private static let logger = Logger(subsystem: "com.TablePro", category: "SourceObjectSyncBuilder")

    private let targetDriver: any PluginDatabaseDriver
    private let targetDatabaseType: DatabaseType
    internal let indexSchema: String?
    private let scriptText: SQLScriptText
    private let changeBuilder: SchemaSyncScriptBuilder
    private let classifier = SyncSafetyClassifier()

    internal init(
        targetDriver: any PluginDatabaseDriver,
        targetDatabaseType: DatabaseType,
        indexSchema: String? = nil,
        options: StructureCompareOptions = .default
    ) {
        self.targetDriver = targetDriver
        self.targetDatabaseType = targetDatabaseType
        self.indexSchema = indexSchema
        self.scriptText = SQLScriptText(
            databaseType: targetDatabaseType,
            grammar: SQLLexicalResolver.readings(
                for: targetDatabaseType, session: targetDriver.sessionLexicalState
            ).execution
        )
        self.changeBuilder = SchemaSyncScriptBuilder(
            targetDriver: targetDriver, targetDatabaseType: targetDatabaseType, targetSchema: indexSchema, options: options
        )
    }

    internal func build(for result: CompareObjectResult, action: TableSyncAction) throws -> [SyncStatement] {
        if action != .skip, let refusal = result.scriptRefusal {
            throw CompareSyncError.unsupportedOperation(refusal)
        }
        switch action {
        case .skip:
            return []
        case .create:
            try refuseWithoutACreateStatement(result)
            let indexes = try indexCreationStatements(for: result)
            return createStatements(for: result, isReplacement: false) + indexes
        case .alter:
            if result.definitionMatches, result.sourceIndexes != nil {
                return try indexChangeStatements(for: result)
            }
            try refuseWithoutACreateStatement(result)
            guard replacesInPlace(result.identity, with: result) else {
                let indexes = try indexCreationStatements(for: result)
                return try dropStatements(for: result, isReplacement: true)
                    + createStatements(for: result, isReplacement: false)
                    + indexes
            }
            return createStatements(for: result, isReplacement: true)
        case .drop:
            return try dropStatements(for: result, isReplacement: false)
        }
    }

    private func indexCreationStatements(for result: CompareObjectResult) throws -> [SyncStatement] {
        let indexes = (result.sourceIndexes ?? []).filter { !$0.isPrimary }
        guard !indexes.isEmpty else { return [] }
        try refuseIndexesInAnotherSchema(result)
        return try changeBuilder.changeStatements(
            on: result.identity.name,
            objectName: result.identity.displayName,
            changes: indexes.map(SchemaChange.addIndex)
        )
    }

    private func indexChangeStatements(for result: CompareObjectResult) throws -> [SyncStatement] {
        guard !result.changes.isEmpty else { return [] }
        try refuseIndexesInAnotherSchema(result)
        let refreshHazard = classifier.concurrentRefreshHazard(
            on: result.identity, from: result.targetIndexes ?? [], to: result.sourceIndexes ?? []
        )
        return try changeBuilder.changeStatements(
            on: result.identity.name,
            objectName: result.identity.displayName,
            changes: result.changes
        ) { change in
            guard let refreshHazard, case .deleteIndex(let index) = change,
                  ConcurrentRefreshIndexRule.isUsable(index)
            else { return [] }
            return [refreshHazard]
        }
    }

    private func refuseIndexesInAnotherSchema(_ result: CompareObjectResult) throws {
        guard let indexSchema, result.identity.schema == indexSchema else {
            Self.logger.error(
                "Refused index statements for \(result.identity.name, privacy: .private(mask: .hash)) outside the schema its definition creates it in"
            )
            throw CompareSyncError.unsupportedOperation(
                String(
                    format: String(
                        localized: "%@ cannot be scripted with its indexes, because the target's index statements would name a different schema than its definition."
                    ),
                    result.identity.displayName
                )
            )
        }
    }

    private func refuseWithoutACreateStatement(_ result: CompareObjectResult) throws {
        let definition = result.sourceDefinition.joined(separator: "\n")
        guard let defect = SourceDefinitionDefect.of(definition: definition, sentAs: scriptText) else { return }
        let isSeveral = defect == .severalStatements
        let reason = isSeveral ? "several statements" : "no CREATE statement"
        Self.logger.fault(
            "Refused to script \(result.identity.kind.rawValue, privacy: .public) \(result.identity.name, privacy: .private(mask: .hash)): \(reason, privacy: .public)"
        )
        guard !isSeveral else { throw CompareSyncError.severalStatements(in: result.identity.displayName) }
        throw CompareSyncError.unsupportedOperation(
            String(
                format: String(localized: "%@ cannot be scripted, because its definition is not a statement that recreates it."),
                result.identity.displayName
            )
        )
    }

    // Measured on Oracle 23ai: DROP then a refused CREATE left no trigger, a refused CREATE OR REPLACE alone kept it VALID.
    internal func replacesInPlace(_ existing: CompareObjectIdentity, with replacement: CompareObjectResult) -> Bool {
        guard targetDriver.replacesDefinitionsInPlace,
              existing.kind == replacement.identity.kind,
              existing.kind != .materializedView,
              replacement.sourceIndexes == nil,
              let first = scriptText.sendableStatements(
                  ofForeignText: replacement.sourceDefinition.joined(separator: "\n")
              )?.first
        else { return false }
        let leadingWords = first.split(whereSeparator: \.isWhitespace).prefix(3).map { $0.uppercased() }
        return leadingWords == ["CREATE", "OR", "REPLACE"]
    }

    // Oracle stores a unit VALID only with its own `;`, and a `CALL` trigger only without one.
    private func createStatements(for result: CompareObjectResult, isReplacement: Bool) -> [SyncStatement] {
        let definition = result.sourceDefinition.joined(separator: "\n")
        let format = isReplacement ? String(localized: "Replace %1$@ %2$@") : String(localized: "Create %1$@ %2$@")
        let summary = String(
            format: format, result.identity.kind.displayName.lowercased(), result.identity.displayName
        )
        let create = (scriptText.sendableStatements(ofForeignText: definition) ?? []).map { sql in
            SyncStatement(sql: sql, objectName: result.identity.displayName, summary: summary)
        }
        guard let scope = result.sourceCreationScope, !create.isEmpty else { return create }
        return scoped(create, in: scope, for: result.identity, summary: summary)
    }

    // Each closing statement is a scope its opening partner opens, so a failed run still puts back what ran.
    private func scoped(
        _ create: [SyncStatement],
        in scope: PluginStatementScope,
        for identity: CompareObjectIdentity,
        summary: String
    ) -> [SyncStatement] {
        let key = "creation|\(identity.id)"
        let last = scope.closing.count - 1
        let pairs = min(scope.opening.count, scope.closing.count)
        let opening = scope.opening.enumerated().map { index, sql in
            SyncStatement(
                sql: sql,
                objectName: identity.displayName,
                summary: summary,
                sessionEffect: index < pairs
                    ? .opens(scope: "\(key)|\(last - index)", closingSQL: scope.closing[last - index])
                    : nil
            )
        }
        let closing = scope.closing.enumerated().map { index, sql in
            SyncStatement(
                sql: sql,
                objectName: identity.displayName,
                summary: summary,
                sessionEffect: last - index < pairs ? .closes(scope: "\(key)|\(index)") : nil
            )
        }
        return opening + create + closing
    }

    private func dropStatements(for result: CompareObjectResult, isReplacement: Bool) throws -> [SyncStatement] {
        guard let keyword = dropKeyword(for: result.identity.kind) else { return [] }
        let sql = dialectDrop(for: result.identity) ?? "DROP \(keyword) \(qualified(result.identity))"
        let summary = isReplacement
            ? String(
                format: String(localized: "Replace %1$@ %2$@"),
                result.identity.kind.displayName.lowercased(), result.identity.displayName
            )
            : String(
                format: String(localized: "Drop %1$@ %2$@"),
                result.identity.kind.displayName.lowercased(), result.identity.displayName
            )
        let hazards = dropHazards(for: result, isReplacement: isReplacement)
        guard let statements = scriptText.sendableStatements(ofForeignText: sql) else {
            throw CompareSyncError.severalStatements(in: result.identity.displayName)
        }
        return statements.map { statement in
            SyncStatement(
                sql: statement,
                objectName: result.identity.displayName,
                summary: summary,
                hazards: hazards
            )
        }
    }

    private func dropHazards(for result: CompareObjectResult, isReplacement: Bool) -> [SyncHazard] {
        let recreatedIndexes = isReplacement ? (result.sourceIndexes ?? []) : []
        let hazards = classifier.hazards(
            forDropping: result.identity,
            isReplacement: isReplacement,
            recreatesIndexes: !recreatedIndexes.isEmpty
        )
        guard isReplacement, let current = result.targetIndexes,
              let refreshHazard = classifier.concurrentRefreshHazard(
                  on: result.identity, from: current, to: recreatedIndexes
              )
        else { return hazards }
        return hazards + [refreshHazard]
    }

    /// A routine and a trigger are not addressed by name alone on every engine. PostgreSQL needs an
    /// overloaded routine's argument list and spells a trigger drop `DROP TRIGGER name ON table`,
    /// while MySQL rejects the argument list and takes no `ON`. Only the driver knows which, so the
    /// bare qualified name is the fallback rather than the rule.
    private func dialectDrop(for identity: CompareObjectIdentity) -> String? {
        switch identity.kind {
        case .procedure, .function:
            return targetDriver.generateDropRoutineSQL(
                name: identity.name,
                signature: identity.signature,
                schema: identity.schema,
                isFunction: identity.kind == .function
            )
        case .trigger:
            guard let table = identity.signature, !table.isEmpty else { return nil }
            return targetDriver.generateDropTriggerSQL(
                name: identity.name, table: table, schema: identity.schema
            )
        case .view, .materializedView, .table, .sequence:
            return nil
        }
    }

    private func dropKeyword(for kind: CompareObjectKind) -> String? {
        switch kind {
        case .view: return "VIEW"
        case .materializedView: return "MATERIALIZED VIEW"
        case .procedure: return "PROCEDURE"
        case .function: return "FUNCTION"
        case .trigger: return "TRIGGER"
        case .table, .sequence: return nil
        }
    }

    private func qualified(_ identity: CompareObjectIdentity) -> String {
        SchemaQualifiedName.render(
            name: identity.name,
            schema: identity.schema,
            databaseType: targetDatabaseType,
            quote: targetDriver.quoteIdentifier
        )
    }
}
