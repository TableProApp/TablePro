//
//  ConnectionEnvironmentTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProConnectionLibrary
import Testing

struct ConnectionEnvironmentTests {
    @Test("An environment shows as its name with the connection's Safe Mode symbol, and none shows nothing")
    func badgePairsTheNameWithSafeMode() throws {
        #expect(ConnectionEnvironmentBadge(environment: .none, safeMode: .readOnly) == nil)
        for level in SafeModeLevel.allCases {
            let badge = try #require(ConnectionEnvironmentBadge(environment: .production, safeMode: level))
            #expect(badge.title == ConnectionEnvironment.production.displayName)
            #expect(badge.safeModeSymbol == level.iconName)
            #expect(NSImage(systemSymbolName: badge.safeModeSymbol, accessibilityDescription: nil) != nil, "\(level)")
        }
    }

    @Test("VoiceOver reads the environment and the Safe Mode choice together")
    func badgeAccessibilityLabel() throws {
        let badge = try #require(ConnectionEnvironmentBadge(environment: .staging, safeMode: .readOnly))
        #expect(badge.accessibilityLabel == String(
            format: String(localized: "%1$@, Safe Mode: %2$@"),
            "Staging environment",
            SafeModeLevel.readOnly.displayName
        ))
    }

    @Test("VoiceOver names the environment so Local does not read as the Local only sync flag")
    func accessibilityNames() {
        #expect(ConnectionEnvironment.none.accessibilityName == nil)
        #expect(ConnectionEnvironment.production.accessibilityName == "Production environment")
        #expect(ConnectionEnvironment.staging.accessibilityName == "Staging environment")
        #expect(ConnectionEnvironment.development.accessibilityName == "Development environment")
        #expect(ConnectionEnvironment.local.accessibilityName == "Local environment")
    }

    @Test("The stored field reads back as its environment, and a missing or unknown value as none")
    func storedValue() {
        #expect(ConnectionEnvironment.stored(in: [ConnectionEnvironment.fieldKey: "production"]) == .production)
        #expect(ConnectionEnvironment.stored(in: [ConnectionEnvironment.fieldKey: "local"]) == .local)
        #expect(ConnectionEnvironment.stored(in: [ConnectionEnvironment.fieldKey: "qa"]) == .none)
        #expect(ConnectionEnvironment.stored(in: [:]) == .none)
        #expect(ConnectionEnvironment.stored(in: nil) == .none)
    }
}
