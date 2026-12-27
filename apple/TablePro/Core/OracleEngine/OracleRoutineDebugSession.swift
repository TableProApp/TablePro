import Foundation
import TableProFFI
import TableProPluginKit

nonisolated final class OracleRoutineDebugSession: PluginDebugSession, @unchecked Sendable {
    private let session: EngineDebugSession
    let output: AsyncStream<String>
    let supportedCommands: Set<PluginDebugCommand>

    init(session: EngineDebugSession) {
        self.session = session
        supportedCommands = Set(session.commands().map(OracleDebugMapping.command))
        output = AsyncStream { continuation in
            let task = Task {
                while !Task.isCancelled, let notice = await session.nextNotice() {
                    continuation.yield(OracleDebugText.line(for: notice))
                }
                continuation.finish()
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func firstStop() async throws -> PluginDebugStop {
        try await worded { OracleDebugMapping.stop(try await session.firstStop()) }
    }

    func perform(_ command: PluginDebugCommand) async throws -> PluginDebugStop {
        try await worded { OracleDebugMapping.stop(try await session.perform(command: OracleDebugMapping.command(command))) }
    }

    func source(of unit: PluginDebugUnit) async throws -> String {
        try await worded { try await session.source(unitIdentity: unit.identity) }
    }

    func stack() async throws -> [PluginDebugFrame] {
        try await worded { try await session.stack().map(OracleDebugMapping.frame) }
    }

    func variables(inFrame level: Int) async throws -> [PluginDebugVariable] {
        guard let level = UInt32(exactly: level) else { return [] }
        return try await worded { try await session.variables(frameLevel: level).map(OracleDebugMapping.variable) }
    }

    func setBreakpoint(_ breakpoint: PluginDebugBreakpoint) async throws -> PluginDebugBreakpoint? {
        guard let asked = OracleDebugMapping.breakpoint(breakpoint) else { return nil }
        return try await worded {
            try await session.setBreakpoint(breakpoint: asked).map {
                PluginDebugBreakpoint(unitIdentity: $0.unitIdentity, line: Int($0.line))
            }
        }
    }

    func removeBreakpoint(_ breakpoint: PluginDebugBreakpoint) async throws {
        guard let asked = OracleDebugMapping.breakpoint(breakpoint) else { return }
        try await worded { try await session.removeBreakpoint(breakpoint: asked) }
    }

    func stop() async -> PluginDebugStopOutcome {
        OracleDebugMapping.stopOutcome(await session.stop())
    }

    private func worded<Value>(_ body: () async throws -> Value) async throws -> Value {
        do {
            return try await body()
        } catch {
            throw OracleDebugText.error(for: error, host: nil)
        }
    }
}
