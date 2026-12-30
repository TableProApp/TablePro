//
//  ConnectionPasswordKind.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// What a connection's built-in password holds, which decides the words the form and the prompts use for it.
enum ConnectionPasswordKind: Equatable, Sendable {
    case password
    case apiToken
    case accessToken

    init(connectionMode: ConnectionMode, fields: [ConnectionField], values: [String: String]) {
        if connectionMode == .apiOnly {
            self = .apiToken
        } else if fields.takesEntraAccessToken(forValues: values) {
            self = .accessToken
        } else {
            self = .password
        }
    }

    var title: String {
        switch self {
        case .password: return String(localized: "Password")
        case .apiToken: return String(localized: "API Token")
        case .accessToken: return String(localized: "Access Token")
        }
    }

    var storageTitle: String {
        switch self {
        case .password: return String(localized: "Save Password")
        case .apiToken: return String(localized: "Save API Token")
        case .accessToken: return String(localized: "Save Access Token")
        }
    }

    var askTitle: String {
        switch self {
        case .password: return String(localized: "Prompt for Password")
        case .apiToken: return String(localized: "Prompt for API Token")
        case .accessToken: return String(localized: "Prompt for Access Token")
        }
    }

    func promptTitle(connectionName: String) -> String {
        switch self {
        case .password: return String(format: String(localized: "Enter the Password for “%@”"), connectionName)
        case .apiToken: return String(format: String(localized: "Enter the API Token for “%@”"), connectionName)
        case .accessToken: return String(format: String(localized: "Enter the Access Token for “%@”"), connectionName)
        }
    }

    var refusedMessage: String {
        switch self {
        case .password: return String(localized: "The password wasn’t accepted. Try again.")
        case .apiToken: return String(localized: "The API token wasn’t accepted. Try again.")
        case .accessToken: return String(localized: "The access token wasn’t accepted. Try again.")
        }
    }
}

extension PluginManager {
    func passwordKind(for connection: DatabaseConnection) -> ConnectionPasswordKind {
        ConnectionPasswordKind(
            connectionMode: connectionMode(for: connection.type),
            fields: additionalConnectionFields(for: connection.type),
            values: connection.additionalFields
        )
    }
}
