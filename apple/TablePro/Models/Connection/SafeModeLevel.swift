//
//  SafeModeLevel.swift
//  TablePro
//

import SwiftUI
import TableProUIModels

internal enum SafeModeLevel: String, Codable, CaseIterable, Identifiable {
    case silent = "silent"
    case alert = "alert"
    case alertFull = "alertFull"
    case safeMode = "safeMode"
    case safeModeFull = "safeModeFull"
    case readOnly = "readOnly"
}

internal extension SafeModeLevel {
    init(wireValue: String?, isReadOnly: Bool) {
        guard let wireValue else {
            self = isReadOnly ? .readOnly : .silent
            return
        }
        if let level = SafeModeLevel(rawValue: wireValue) {
            self = level
            return
        }
        switch wireValue {
        case "off": self = .silent
        case "confirmWrites": self = .alert
        default: self = isReadOnly ? .readOnly : .alert
        }
    }

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .silent: return String(localized: "Silent")
        case .alert: return String(localized: "Alert")
        case .alertFull: return String(localized: "Alert (Full)")
        case .safeMode: return String(localized: "Safe Mode")
        case .safeModeFull: return String(localized: "Safe Mode (Full)")
        case .readOnly: return String(localized: "Read-Only")
        }
    }

    /// Ordered weakest to strongest by what each level actually prevents, not by declaration order.
    var strictness: Int {
        switch self {
        case .silent: return 0
        case .alert: return 1
        case .alertFull: return 2
        case .safeMode: return 3
        case .safeModeFull: return 4
        case .readOnly: return 5
        }
    }

    var blocksAllWrites: Bool {
        self == .readOnly
    }

    var requiresConfirmation: Bool {
        switch self {
        case .alert, .alertFull, .safeMode, .safeModeFull: return true
        case .silent, .readOnly: return false
        }
    }

    var requiresAuthentication: Bool {
        switch self {
        case .safeMode, .safeModeFull: return true
        case .silent, .alert, .alertFull, .readOnly: return false
        }
    }

    var appliesToAllQueries: Bool {
        switch self {
        case .alertFull, .safeModeFull: return true
        case .silent, .alert, .safeMode, .readOnly: return false
        }
    }

    /// Filled exactly when `appliesToAllQueries`, so the fill says one thing: this level gates
    /// reads as well as writes. Silent and Read-Only differ by the padlock's shape instead.
    var iconName: String {
        switch self {
        case .silent: return "lock.open"
        case .alert: return "exclamationmark.triangle"
        case .alertFull: return "exclamationmark.triangle.fill"
        case .safeMode: return "lock.shield"
        case .safeModeFull: return "lock.shield.fill"
        case .readOnly: return "lock"
        }
    }

    var badgeColor: Color {
        switch self {
        case .silent: return .secondary
        case .alert, .alertFull: return .orange
        case .safeMode, .safeModeFull, .readOnly: return .red
        }
    }

    static func from(urlInteger value: Int) -> SafeModeLevel? {
        switch value {
        case 0: return .silent
        case 1: return .alert
        case 2: return .readOnly
        default: return nil
        }
    }
}

// The picker's choice for each level: the stored values are the presentation's, one to one.
internal extension SafeModeLevel {
    var presentation: SafeModePresentation {
        SafeModePresentation(storedValue: rawValue)
    }

    init(_ presentation: SafeModePresentation) {
        self = SafeModeLevel(rawValue: presentation.storedValue) ?? .readOnly
    }
}
