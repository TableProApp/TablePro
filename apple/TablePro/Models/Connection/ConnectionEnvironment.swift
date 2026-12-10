//
//  ConnectionEnvironment.swift
//  TablePro
//

import Foundation

// Stored as the app-managed `additionalFields["environment"]` key, so it syncs with the existing field set.
nonisolated enum ConnectionEnvironment: String, CaseIterable, Identifiable, Sendable {
    case none
    case production
    case staging
    case development
    case local

    static let fieldKey = "environment"

    // A value from a newer release, or a hand-edited file, shows as no environment.
    static func stored(in fields: [String: String]?) -> ConnectionEnvironment {
        fields?[fieldKey].flatMap(ConnectionEnvironment.init(rawValue:)) ?? .none
    }

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .none: return String(localized: "None")
        case .production: return String(localized: "Production")
        case .staging: return String(localized: "Staging")
        case .development: return String(localized: "Development")
        case .local: return String(localized: "Local")
        }
    }

    // "Local" alone would read like the row's "Local only" sync flag.
    var accessibilityName: String? {
        switch self {
        case .none: return nil
        case .production: return String(localized: "Production environment")
        case .staging: return String(localized: "Staging environment")
        case .development: return String(localized: "Development environment")
        case .local: return String(localized: "Local environment")
        }
    }
}
