//
//  PostgreSQLRoutineCallForm.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit

enum PostgreSQLRoutineCallForm {
    private static let volatileCode = "v"

    static func form(for routine: PostgreSQLDebugRoutine) throws -> PluginRoutineCallForm {
        guard !routine.returnsTrigger else {
            throw PluginRoutineRunError.notCallable(routine: routine.displayName)
        }
        if routine.takesPseudoType, let first = routine.parameters.first {
            throw PluginRoutineRunError.unsupportedParameter(name: first.name, typeName: first.typeName)
        }
        return PluginRoutineCallForm(
            parameters: routine.parameters.indices.map { parameter(at: $0, of: routine) },
            isRepeatable: !routine.isProcedure && routine.volatility.map { $0 != volatileCode } ?? false
        ) { markers in
            try statement(for: routine, markers: markers)
        }
    }

    // A parameter without a marker takes its own default expression, so the call still names this overload.
    static func statement(for routine: PostgreSQLDebugRoutine, markers: [String?]) throws -> String {
        try PostgreSQLRoutineDebugProtocol.callStatement(for: routine) { index, castType in
            let type = readableTypeName(castType)
            if markers.indices.contains(index), let marker = markers[index] {
                return ":\(marker)::\(type)"
            }
            let expression = try PostgreSQLRoutineDebugProtocol.defaultExpression(
                of: routine.parameters[index],
                at: index,
                in: routine
            )
            return "(\(expression))::\(type)"
        }
    }

    // The person reads this text in a query tab. pg_catalog's own names hold no keyword that a qualified name can't be.
    static func readableTypeName(_ quoted: String) -> String {
        let prefix = "\"pg_catalog\".\""
        guard quoted.hasPrefix(prefix), quoted.hasSuffix("\"") else { return quoted }
        let name = quoted.dropFirst(prefix.count).dropLast()
        guard let first = name.unicodeScalars.first, first == "_" || ("a"..."z").contains(first),
              name.unicodeScalars.allSatisfy({ $0 == "_" || ("a"..."z").contains($0) || ("0"..."9").contains($0) })
        else { return quoted }
        return "pg_catalog.\(name)"
    }

    private static func parameter(at index: Int, of routine: PostgreSQLDebugRoutine) -> PluginRoutineParameter {
        let parameter = routine.parameters[index]
        // PostgreSQL before 9.4 can't say what a default is, so that parameter asks for a value.
        let hasReadableDefault = parameter.hasDefault
            && routine.defaultExpressions.indices.contains(index)
            && routine.defaultExpressions[index] != nil
        return PluginRoutineParameter(
            name: parameter.name,
            typeName: parameter.typeName,
            takesValue: parameter.mode != .output,
            defaultValue: hasReadableDefault ? .declared : .none
        )
    }
}

extension PostgreSQLPluginDriver: PluginRoutineRunning {
    func canRunRoutine(_ routine: PluginRoutineInfo) -> Bool {
        canRunRoutines && PostgreSQLRoutineDebugProtocol.isCallable(routine)
    }

    func routineCallForm(for routine: PluginRoutineInfo) async throws -> PluginRoutineCallForm {
        guard let identity = routine.identity else { throw PluginRoutineRunError.notFound(routine: routine.name) }
        return try PostgreSQLRoutineCallForm.form(for: await debugRoutine(identity: identity, name: routine.name))
    }
}
