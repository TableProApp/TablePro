import Foundation
import TableProFFI
import TableProPluginKit

// The members the core has no call for yet. Each one has its place here and nowhere else.
nonisolated extension OracleEngineDriver {
    // MARK: - Session

    func switchSchema(to schema: String) async throws {
        guard schema != currentSchema else { return }
        throw OracleEngineError(.unavailable)
    }

    func switchDatabase(to database: String) async throws {
        try await switchSchema(to: database)
    }

    var connectionWarning: String? { nil }

    // MARK: - Whole schemas

    // PluginKit reads one table at a time until these come.
    var fetchesAllColumnsInOneRequest: Bool { false }
    var providesBulkForeignKeyFetch: Bool { false }

    func fetchAllDatabaseMetadata() async throws -> [PluginDatabaseMetadata] {
        try await fetchSchemas().map { PluginDatabaseMetadata(name: $0) }
    }

    // MARK: - Triggers and partitions

    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] {
        try await triggers(schema: schema) { $0.parentTable == table }
    }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        try await triggers(schema: schema) { _ in true }
    }

    // The list has names alone. When a trigger fires, and whether it is on, come with the details.
    private func triggers(schema: String?, _ belongs: (ObjectEntry) -> Bool) async throws -> [PluginTriggerInfo] {
        let listed = try await objects(schema: schema).filter { $0.kind == .trigger && belongs($0) }
        var triggers: [PluginTriggerInfo] = []
        for trigger in listed {
            let definition = try await definition(
                of: trigger.name, kind: .trigger, schema: trigger.schema, table: trigger.parentTable
            )
            triggers.append(PluginTriggerInfo(
                name: trigger.name,
                table: trigger.parentTable,
                schema: trigger.schema,
                timing: "",
                event: "",
                statement: definition ?? "",
                definition: definition
            ))
        }
        return triggers
    }

    func fetchPartitionDetails(table: String, schema: String?) async throws -> [PluginPartitionInfo] { [] }

    // MARK: - Changes

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? { nil }

    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String? { nil }

    func renameView(name: String, schema: String?, to newName: String) async throws {
        throw OracleEngineError(.unavailable)
    }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? { nil }

    var columnReorderRefusal: String? {
        guard serverRelease?.hasIdentityColumns != false else {
            return String(localized: "Oracle 11g has no invisible columns, so columns cannot be reordered.")
        }
        return OracleEngineFailure.unavailable.message
    }

    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan? {
        throw OracleEngineError(.queryFailed(columnReorderRefusal ?? ""))
    }
}

nonisolated extension OracleEngineDriver: PluginIdentityRestart {
    func identityRestartStatements(table: String, schema: String?, columns: [PluginColumnDefinition]) -> [String] { [] }
}
