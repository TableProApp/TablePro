//
//  AppActivationPolicy.swift
//  TablePro
//

import Foundation
import TableProMCP

internal enum AppSessionOrigin: Equatable, Sendable {
    case user
    case machine
}

internal enum AppActivationRole: Equatable, Sendable {
    case background
    case foreground
}

internal enum AppActivationPolicyDecision {
    // Read before NSApplicationMain: deciding later, even in application(_:open:), leaves the app
    // registered as a foreground app for about 160 ms, a Dock icon the person can see.
    internal static func launchOrigin(for environment: [String: String]) -> AppSessionOrigin {
        BackgroundLaunchFlag.isSet(in: environment) ? .machine : .user
    }

    internal static func origin(
        adopting intents: [LaunchIntent],
        current: AppSessionOrigin,
        isLaunching: Bool
    ) -> AppSessionOrigin {
        if intents.contains(where: \.impliesUserInterface) { return .user }
        guard isLaunching, !intents.isEmpty else { return current }
        return .machine
    }

    internal static func role(origin: AppSessionOrigin, hasUserFacingWindow: Bool) -> AppActivationRole {
        switch origin {
        case .user:
            return .foreground
        case .machine:
            return hasUserFacingWindow ? .foreground : .background
        }
    }
}

internal extension LaunchIntent {
    var impliesUserInterface: Bool {
        switch self {
        case .startMCPServer:
            return false
        case .openConnection,
             .openTable,
             .openQuery,
             .openAssistant,
             .importConnection,
             .openSQLFile,
             .openDatabaseFile,
             .openDataFile,
             .openConnectionShare,
             .openSharedLink,
             .pairIntegration,
             .openDatabaseURL,
             .installPlugin,
             .reopenClosedTab,
             .openSettings,
             .showAcknowledgements:
            return true
        }
    }
}
