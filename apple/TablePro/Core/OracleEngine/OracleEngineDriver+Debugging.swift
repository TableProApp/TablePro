import Foundation
import os
import TableProFFI
import TableProPluginKit

nonisolated enum OracleDebugOptionField {
    static let debugProtocol = "oracleDebugProtocol"
    static let host = "oracleDebuggerHost"
    static let ports = "oracleDebuggerPorts"
}

nonisolated extension OracleEngineDriver: PluginRoutineDebugging {
    var canDebugRoutines: Bool { true }

    func debugTarget(for routine: PluginRoutineInfo) -> PluginDebugTarget? {
        let kind: ObjectKindTag
        switch routine.kind {
        case .procedure: kind = .procedure
        case .function: kind = .function
        @unknown default: return nil
        }
        if let language = routine.language, language.uppercased() != "PL/SQL" { return nil }
        let schema = effectiveSchema(routine.schema?.isEmpty == false ? routine.schema : nil)
        return engine?.debugTarget(schema: schema, name: routine.name, kind: kind).map(OracleDebugMapping.target)
    }

    func debugTargets(schema: String?) async throws -> [PluginDebugTarget] {
        let owner = effectiveSchema(schema?.isEmpty == false ? schema : nil)
        return try await debugCall { try await $0.debugTargets(schema: owner, cancel: $1) }.map(OracleDebugMapping.target)
    }

    func prepareDebug(_ target: PluginDebugTarget) async throws -> PluginDebugPlan {
        // The core reads the identity, which holds the kind, so the one named here is never used.
        let unit = EngineDebugUnit(identity: target.identity, schema: target.schema, name: target.name, kind: .procedure)
        let plan = try await debugCall { try await $0.prepareDebug(target: unit, cancel: $1) }
        return OracleDebugMapping.plan(plan, for: target)
    }

    // The core opens the two sessions itself, so `sessions` stays unused.
    func startDebug(
        _ request: PluginDebugRequest,
        sessions: any PluginDebugSessionSource
    ) async throws -> any PluginDebugSession {
        let asked = OracleDebugMapping.request(
            request, schema: currentSchema, startup: state.withLockUnchecked { $0.startupCommands }
        )
        let session = try await debugCall(host: request.optionValues[OracleDebugOptionField.host]) {
            try await $0.startDebug(request: asked, cancel: $1)
        }
        return OracleRoutineDebugSession(session: session)
    }

    private func debugCall<Value: Sendable>(
        host: String? = nil,
        _ body: (EngineSession, CancelToken) async throws -> Value
    ) async throws -> Value {
        try await requireOneContainer()
        let engine = try openEngine()
        let token = CancelToken()
        do {
            return try await withTaskCancellationHandler {
                try await body(engine, token)
            } onCancel: {
                token.cancel()
            }
        } catch {
            throw OracleDebugText.error(for: error, host: host)
        }
    }
}
