import Foundation
import os
import TableProFFI
import TableProPluginKit

nonisolated extension OracleEngineDriver {
    // MARK: - Drops

    // Each forgives an object that isn't there, so a dump also restores into a schema that never had it.
    func generateDropRelationSQL(name: String, kind: PluginExportObjectKind, schema: String?) -> String? {
        let target = dropTarget(name, schema: schema)
        let plan: EnginePlan?
        switch kind {
        case .table:
            plan = engine?.planTableChange(table: target, change: .drop(cascade: false, ifExists: true))
        case .view:
            plan = engine?.planObjectDrop(object: .view, name: target, ifExists: true)
        case .materializedView:
            plan = engine?.planObjectDrop(object: .materializedView, name: target, ifExists: true)
        default:
            plan = nil
        }
        return Self.statements(plan)?.first
    }

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? {
        dropProgram(.trigger, name: name, schema: schema)
    }

    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String? {
        dropProgram(isFunction ? .function : .procedure, name: name, schema: schema)
    }

    private func dropProgram(_ kind: EngineProgramKind, name: String, schema: String?) -> String? {
        let target = dropTarget(name, schema: schema)
        return Self.statements(engine?.planProgramDrop(kind: kind, name: target, ifExists: true))?.first
    }

    private func dropTarget(_ name: String, schema: String?) -> TableName {
        Self.dropTarget(name, schema: schema, currentSchema: currentSchema)
    }

    // Unqualified in the current schema, so a dump restores into a schema of another name.
    static func dropTarget(_ name: String, schema: String?, currentSchema: String?) -> TableName {
        let owner = schema?.trimmingCharacters(in: .whitespacesAndNewlines)
        let isLocal = owner?.isEmpty != false || owner == currentSchema
        return TableName(schema: isLocal ? nil : owner, name: name)
    }

    // MARK: - Names and comments

    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        guard objectType != "VIEW" else { return try await renameView(name: name, schema: schema, to: newName) }
        let table = tableName(name, schema: schema)
        let plan = try openEngine().planTableChange(table: table, change: .rename(name: newName))
        try await run(plan) { OracleEngineStructure.sentence(for: $0, column: name) }
    }

    func renameView(name: String, schema: String?, to newName: String) async throws {
        let view = tableName(name, schema: schema)
        let plan = try await call { try await $0.planViewRename(view: view, name: newName, cancel: $1) }
        let isOwn = effectiveSchema(schema) == state.withLockUnchecked { $0.schema }
        try await run(plan) { _ in
            guard !isOwn else {
                return String(format: String(localized: "%@ is no longer a view, so it was not renamed."), name)
            }
            return String(
                // swiftlint:disable:next line_length
                format: String(localized: "Oracle renames a view only in the schema of the user signed in, so this view in %@ cannot be renamed."),
                effectiveSchema(schema)
            )
        }
    }

    private func run(_ plan: EnginePlan, refused sentence: (SaveBlockerTag) -> String) async throws {
        if let refusal = plan.refusal { throw OracleEngineError(.queryFailed(sentence(refusal))) }
        for statement in plan.statements {
            _ = try await follow(statement)
        }
    }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        guard let kind = OracleEngineStructure.relationKind(objectType) else { return nil }
        let table = tableName(name, schema: schema)
        return Self.statements(engine?.planComment(kind: kind, name: table, comment: comment ?? ""))?.first
    }

    // MARK: - Column order

    var columnReorderRefusal: String? {
        guard serverRelease?.hasIdentityColumns == false else { return nil }
        return String(localized: "Oracle 11g has no invisible columns, so columns cannot be reordered.")
    }

    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan? {
        if let columnReorderRefusal { throw OracleEngineError(.queryFailed(columnReorderRefusal)) }
        let name = tableName(table, schema: schema)
        let reorder = try await call { try await $0.planColumnReorder(table: name, wanted: desiredOrder, cancel: $1) }
        return try OracleEngineStructure.reorderPlan(reorder, table: table)
    }
}

nonisolated extension OracleEngineDriver: PluginIdentityRestart {
    func identityRestartStatements(table: String, schema: String?, columns: [PluginColumnDefinition]) -> [String] {
        guard supportsIdentityColumns else { return [] }
        let columns = columns.map { OracleEngineStructure.column($0, supportsIdentity: true) }
        let name = tableName(table, schema: schema)
        return Self.statements(engine?.planIdentityRestart(table: name, columns: columns)) ?? []
    }
}
