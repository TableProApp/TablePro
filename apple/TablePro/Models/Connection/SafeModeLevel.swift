//
//  SafeModeLevel.swift
//  TablePro
//

import Foundation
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

    // The picker's words: the tile, and for the two Ask tiles whether they ask for every statement.
    var displayName: String {
        presentation.name(proof: .recent)
    }

    // Weakest to strongest by what each level prevents, not by declaration order.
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

    // The tile's symbol; the name in help and VoiceOver says whether it asks for every statement.
    var iconName: String {
        presentation.tile.symbolName(proof: .recent)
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

    // The switch's one name, in the Safe Mode menu and in the connection editor.
    static var everyStatementTitle: String {
        String(localized: "Ask for Every Statement")
    }

    static var everyStatementDetail: String {
        String(localized: "Not only for changes.")
    }
}
