import Foundation
import TableProDamengCore
import TableProPluginKit

extension DamengPluginDriver {
    // ALL_OBJECTS tells a procedure from a function; ALL_SOURCE files both under TYPE 'PROC'.
    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        let owner = effectiveSchema(schema)
        let rows = try await catalogRows(DamengCatalogQueries.objects(schema: owner, types: ["PROCEDURE", "FUNCTION"]))
        return rows.compactMap(DamengCatalogQueries.objectRow).map { object in
            let objectType = object.type.uppercased()
            var attributes: [PluginObjectAttribute] = []
            if let status = object.status, !status.isEmpty {
                attributes.append(PluginObjectAttribute(label: "Status", value: status))
            }
            return PluginRoutineInfo(
                name: object.name,
                kind: objectType == "PROCEDURE" ? .procedure : .function,
                schema: owner,
                returnType: nil,
                language: "DMSQL",
                argumentSignature: nil,
                identity: objectType,
                attributes: attributes
            )
        }
    }

    // ALL_SOURCE answers no rows for a routine the session cannot see, which is a privilege answer.
    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        let query = DamengCatalogQueries.routineSource(
            schema: effectiveSchema(routine.schema),
            name: routine.name,
            isFunction: routine.kind == .function
        )
        guard let definition = DamengCatalogQueries.sourceText(try await catalogRows(query)) else {
            throw PluginObjectSourceError.insufficientPrivilege(routine.name)
        }
        return definition
    }
}
