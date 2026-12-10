//
//  AgentModeSafeModeFloor.swift
//  TablePro
//

import Foundation

// The floor an Assistant conversation that can run queries puts on its connection. It reaches the gates through
// `ConnectionSession.safeModeLevel`, since `DatabaseConnection.safeModeFloor` is read off the main actor. A promise
// about how the app behaves, not a security boundary: `ChatToolTarget` and the execution gate hold the model.
@MainActor
internal enum AgentModeSafeModeFloor {
    // Any open conversation on the connection, in any window, since they share one registry. None while the Assistant
    // is off, since nothing can send it a message.
    internal static func isActive(for connectionId: UUID, registry: AgentSessionRegistry = .shared) -> Bool {
        AppSettingsManager.shared.ai.enabled && registry.holdsSafeModeFloor(for: connectionId)
    }

    internal static func effectiveFloor(for connection: DatabaseConnection) -> SafeModeFloor? {
        SafeModeFloor.resolve(
            isEngineReadOnly: PluginMetadataRegistry.shared
                .snapshot(for: connection.type)?.capabilities.isEngineReadOnly ?? false,
            opensRemoteDatabaseFile: connection.opensRemoteDatabaseFile,
            managedMinimum: ManagedPolicyResolver.minimumSafeModeLevel(policy: ManagedPolicyReader.shared),
            isAgentModeActive: isActive(for: connection.id)
        )
    }

    internal static func level(for connection: DatabaseConnection) -> SafeModeLevel {
        status(for: connection).level
    }

    internal static func status(for connection: DatabaseConnection) -> SafeModeStatus {
        let floor = effectiveFloor(for: connection)
        return SafeModeStatus(
            level: floor?.raising(connection.preferredSafeModeLevel) ?? connection.preferredSafeModeLevel,
            floor: floor
        )
    }

    // `ExecutionGateProvider` reads the session's cached level, so a floor change is written through. Nothing goes
    // to the connection on disk, so the user's own level comes back once the floor goes.
    internal static func reapply(for connectionId: UUID) {
        DatabaseManager.shared.refreshSafeModeFloor(for: connectionId)
    }
}
