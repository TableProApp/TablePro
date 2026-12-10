import AppKit
import TableProUIModels

internal struct PendingConnectionRecovery {
    let action: ConnectionRecoveryAction
    let connection: DatabaseConnection
}

@MainActor
internal enum ConnectionRecoveryPerformer {
    // macOS 27 ignores the Local Network anchor and opens Privacy & Security, one row above it.
    private static let localNetworkSettingsURL = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork"
    )

    internal static func canEdit(_ connection: DatabaseConnection) -> Bool {
        ConnectionStorage.shared.loadConnections().contains { $0.id == connection.id }
    }

    internal static func perform(
        _ action: ConnectionRecoveryAction,
        for connection: DatabaseConnection,
        opener: WindowOpener = .shared
    ) {
        RecoveryActionPerformer.perform(RecoveryAction(action), connection: connection, opener: opener)
    }

    internal static func openLocalNetworkSettings() {
        guard let url = localNetworkSettingsURL else { return }
        NSWorkspace.shared.open(url)
    }
}
