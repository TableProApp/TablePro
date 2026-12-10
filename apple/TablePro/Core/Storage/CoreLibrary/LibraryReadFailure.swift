//
//  LibraryReadFailure.swift
//  TablePro
//

import Foundation

internal enum LibraryReadFailure: Equatable, Sendable {
    case libraryDidNotOpen
    case accessDenied
    case damaged
    case unreadable
    case legacyFileUnreadable
    case newerChangeUnreadable
    case rebuildFailed

    internal var message: String {
        switch self {
        case .libraryDidNotOpen:
            String(localized: "TablePro could not open its connection library.")
        case .accessDenied:
            String(localized: "macOS did not let TablePro read the connection library.")
        case .damaged:
            String(localized: "The connection library is damaged, and there is no earlier copy to rebuild it from.")
        case .unreadable:
            String(localized: "The connection library could not be read.")
        case .legacyFileUnreadable:
            String(localized: "connections.json could not be read.")
        case .newerChangeUnreadable:
            String(localized: "Another version of TablePro changed your connections in a way this version cannot read.")
        case .rebuildFailed:
            String(localized: "TablePro could not rebuild the connection library from connections.json.")
        }
    }
}
