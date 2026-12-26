//
//  MSSQLPluginDriver+Routines.swift
//  MSSQLDriverPlugin
//

import Foundation
import TableProMSSQLCore
import TableProPluginKit

extension MSSQLPluginDriver {
    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        try await exportCatalog.fetchRoutines(schema: schema)
    }

    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        try await exportCatalog.fetchRoutineDDL(routine)
    }

    func fetchRoutineDDLForExport(_ routine: PluginRoutineInfo) async throws -> String {
        try await exportCatalog.fetchRoutineDDLForExport(routine)
    }

    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String? {
        exportCatalog.generateDropRoutineSQL(name: name, signature: signature, schema: schema, isFunction: isFunction)
    }

    var providesBulkTriggerFetch: Bool { true }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        try await exportCatalog.fetchAllTriggers(schema: schema)
    }

    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        try await exportCatalog.fetchTriggerDDL(trigger)
    }

    func fetchTriggerDDLForExport(_ trigger: PluginTriggerInfo) async throws -> String {
        try await exportCatalog.fetchTriggerDDLForExport(trigger)
    }
}

extension MSSQLPluginDriver: PluginRoutineRunning {
    func canRunRoutine(_ routine: PluginRoutineInfo) -> Bool {
        !MSSQLRoutineSignature.namesAggregate(routine.argumentSignature)
    }

    func routineCallForm(for routine: PluginRoutineInfo) async throws -> PluginRoutineCallForm {
        let call = try await exportCatalog.routineCall(for: routine)
        return PluginRoutineCallForm(
            parameters: call.parameters.map {
                PluginRoutineParameter(
                    name: $0.name,
                    typeName: $0.typeName,
                    // sys.parameters.has_default_value is set for CLR routines only.
                    defaultValue: $0.isOutput ? .none : .unknown,
                    startsNull: $0.isOutput
                )
            },
            // The server lets no function change data.
            isRepeatable: call.form != .procedure
        ) { markers in
            call.statement(markers: markers)
        }
    }
}
