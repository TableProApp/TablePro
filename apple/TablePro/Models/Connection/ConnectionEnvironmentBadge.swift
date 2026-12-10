//
//  ConnectionEnvironmentBadge.swift
//  TablePro
//

import Foundation

// Text with the connection's Safe Mode symbol: the environment says where it points, the symbol what may run there.
// Neither is tinted, so identity color stays on the engine symbol alone.
struct ConnectionEnvironmentBadge: Equatable, Sendable {
    let environment: ConnectionEnvironment
    let safeModeSymbol: String
    let title: String
    let accessibilityLabel: String

    init?(environment: ConnectionEnvironment, safeMode: SafeModeLevel) {
        guard let spokenName = environment.accessibilityName else { return nil }
        self.environment = environment
        safeModeSymbol = safeMode.iconName
        title = environment.displayName
        accessibilityLabel = String(
            format: String(localized: "%1$@, Safe Mode: %2$@"),
            spokenName,
            safeMode.displayName
        )
    }
}
