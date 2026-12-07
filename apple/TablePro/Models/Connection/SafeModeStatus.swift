//
//  SafeModeStatus.swift
//  TablePro
//

import Foundation

// The connection's own floor cannot see the Assistant's, so the list and the write both read this one.
internal struct SafeModeStatus: Equatable {
    internal let level: SafeModeLevel
    internal let floor: SafeModeFloor?

    internal var offeredLevels: [SafeModeLevel] {
        SafeModeFloor.levels(allowedBy: floor)
    }

    internal func offers(_ candidate: SafeModeLevel) -> Bool {
        floor?.allows(candidate) ?? true
    }

    internal func accepts(_ candidate: SafeModeLevel) -> Bool {
        candidate != level && offers(candidate)
    }

    internal var toolTip: String {
        let current = String(format: String(localized: "Safe Mode: %@"), level.displayName)
        guard let floor else { return current }
        return current + "\n" + floor.explanation
    }
}
