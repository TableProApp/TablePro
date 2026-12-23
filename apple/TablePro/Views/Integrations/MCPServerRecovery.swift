//
//  MCPServerRecovery.swift
//  TablePro
//

import Foundation

// The next step a window beside Settings offers while the MCP server is down, so it never sends anyone to Settings for it.
enum MCPServerRecovery: Equatable {
    case turnOn
    case tryAgain

    // Nothing to press while the server starts or runs.
    init?(state: MCPServerState) {
        switch state {
        case .stopped: self = .turnOn
        case .failed: self = .tryAgain
        case .starting, .running: return nil
        }
    }

    var title: String {
        switch self {
        case .turnOn: String(localized: "Turn On MCP Server")
        case .tryAgain: String(localized: "Try Again")
        }
    }

    // A server that stopped by itself is still turned on in Settings, and writing the same setting starts nothing.
    @MainActor
    func perform(settings: AppSettingsManager = .shared, manager: MCPServerManager = .shared) {
        if self == .turnOn, !settings.mcp.enabled {
            settings.mcp.enabled = true
        } else {
            manager.retry()
        }
    }
}
