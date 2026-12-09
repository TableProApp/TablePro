//
//  ConnectionRecoveryAction.swift
//  TablePro
//

import Foundation

internal enum ConnectionRecoveryAction: Equatable, Sendable {
    case installPlugin
    case openPluginSettings(pluginId: String?)
    case editConnection
    // A refused sign-in: the fix is in the connection, but a password asked for at each connect can just be typed again.
    case editSignIn
    case openLocalNetworkSettings

    internal var title: String {
        switch self {
        case .installPlugin:
            return String(localized: "Install Plugin…")
        case .openPluginSettings:
            return String(localized: "Open Plugin Settings")
        case .editConnection, .editSignIn:
            return String(localized: "Edit Connection…")
        case .openLocalNetworkSettings:
            return String(localized: "Open System Settings")
        }
    }

    internal var symbolName: String {
        switch self {
        case .installPlugin, .openPluginSettings:
            return "puzzlepiece.extension"
        case .editConnection, .editSignIn:
            return "exclamationmark.triangle"
        case .openLocalNetworkSettings:
            return "network.badge.shield.half.filled"
        }
    }

    // A fix made in Settings leaves the connect itself to the user.
    internal var offersRetry: Bool {
        switch self {
        case .openPluginSettings, .openLocalNetworkSettings, .editSignIn:
            return true
        case .installPlugin, .editConnection:
            return false
        }
    }

    // The connection form is where either is fixed, so the form itself never offers them.
    internal var editsConnection: Bool {
        self == .editConnection || self == .editSignIn
    }
}
