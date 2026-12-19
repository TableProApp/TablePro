import Foundation
import TableProDamengCore
import TableProPluginKit

extension DamengPluginDriver {
    // A comparison reads triggers table by table, the same read the Structure pane makes.
    var providesBulkTriggerFetch: Bool { false }

    // Scoped on OWNER, the trigger's own schema, so a schema or database event trigger lists with no table.
    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        try await triggerList(schema: effectiveSchema(schema), table: nil)
    }

    // Scoped on TABLE_OWNER, the subject table's schema.
    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] {
        try await triggerList(schema: effectiveSchema(schema), table: table)
    }

    // Shown as DM stores it when DISABLE has no place in it, rather than not at all.
    func fetchTriggerDefinition(name: String, table: String, schema: String?) async throws -> String? {
        guard let trigger = try await fetchTriggers(table: table, schema: schema).first(where: { $0.name == name })
        else { return nil }
        return trigger.definition
    }

    // A dump restores the trigger as it is: its DISABLE follows its status, or the export fails naming it.
    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        var source = trigger
        if source.definition?.isEmpty ?? true {
            let listed = try await triggerList(schema: effectiveSchema(trigger.schema), table: nil)
            guard let found = listed.first(where: { $0.name == trigger.name }) else {
                throw PluginObjectSourceError.insufficientPrivilege(trigger.name)
            }
            guard found.definition != nil else {
                guard !found.statement.isEmpty else {
                    throw PluginObjectSourceError.insufficientPrivilege(trigger.name)
                }
                throw Self.unplaceableTriggerStatus(trigger.name)
            }
            source = found
        }
        let definition = source.definition ?? ""
        guard let restored = DamengCatalogQueries.triggerWithStatus(
            definition, enabled: source.enabled != false, backslashEscapes: backslashEscapes
        ) else {
            throw Self.unplaceableTriggerStatus(trigger.name)
        }
        return restored
    }

    private static func unplaceableTriggerStatus(_ name: String) -> DamengError {
        DamengError(message: String(
            format: String(localized: """
                TablePro could not find where the body of trigger %@ starts, so it cannot keep the trigger's status in \
                its definition.
                """),
            name
        ))
    }

    private func triggerList(schema: String, table: String?) async throws -> [PluginTriggerInfo] {
        let rows: [[String?]]
        do {
            rows = try await catalogRows(DamengCatalogQueries.triggers(schema: schema, table: table))
        } catch let error as DamengError where DamengCatalogQueries.isMissingColumn(serverCode: error.serverCode) {
            rows = try await catalogRows(DamengCatalogQueries.oracleShapeTriggers(schema: schema, table: table))
        }
        return rows.compactMap(DamengCatalogQueries.triggerRow).map { trigger in
            PluginTriggerInfo(
                name: trigger.name,
                table: trigger.table,
                schema: trigger.schema ?? schema,
                timing: trigger.timing,
                event: trigger.event,
                orientation: trigger.orientation,
                statement: trigger.definition ?? "",
                definition: restorableDefinition(trigger.definition, enabled: trigger.isEnabled),
                enabled: trigger.isEnabled
            )
        }
    }

    // A schema comparison and a dump read this definition, so its DISABLE follows the trigger's status, or it has none
    // and the caller asks `fetchTriggerDDL`, which names the trigger.
    private func restorableDefinition(_ definition: String?, enabled: Bool?) -> String? {
        guard let definition, !definition.isEmpty else { return nil }
        return DamengCatalogQueries.triggerWithStatus(definition, enabled: enabled != false, backslashEscapes: backslashEscapes)
    }
}
