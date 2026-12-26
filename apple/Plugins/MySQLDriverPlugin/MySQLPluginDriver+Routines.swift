//
//  MySQLPluginDriver+Routines.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProMySQLCore
import TableProPluginKit

extension MySQLPluginDriver {
    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        try await exportCatalog.routines(schema: schema)
    }

    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        try await exportCatalog.routineDDL(routine)
    }

    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String? {
        exportCatalog.dropRoutineStatement(name: name, schema: schema, isFunction: isFunction)
    }

    var providesBulkTriggerFetch: Bool { true }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        try await exportCatalog.allTriggers(schema: schema)
    }

    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        try await exportCatalog.triggerDDL(trigger)
    }

    func fetchTriggerDDLForExport(_ trigger: PluginTriggerInfo) async throws -> String {
        try await exportCatalog.triggerDDLForExport(trigger)
    }
}

extension MySQLPluginDriver: PluginRoutineRunning {
    func canRunRoutine(_ routine: PluginRoutineInfo) -> Bool {
        exportCatalog.canCallRoutine(routine)
    }

    func routineCallForm(for routine: PluginRoutineInfo) async throws -> PluginRoutineCallForm {
        let call = try await exportCatalog.routineCall(for: routine)
        return PluginRoutineCallForm(
            parameters: call.parameters.map {
                PluginRoutineParameter(name: $0.name, typeName: $0.typeName, takesValue: $0.mode != .output)
            },
            // READS SQL DATA and DETERMINISTIC are what the author wrote, and the server checks neither.
            isRepeatable: false
        ) { markers in
            call.statement(markers: markers)
        }
    }
}
