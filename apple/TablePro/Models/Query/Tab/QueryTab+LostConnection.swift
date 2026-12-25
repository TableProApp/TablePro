//
//  QueryTab+LostConnection.swift
//  TablePro
//

import Foundation

extension TabExecutionState {
    mutating func failBecauseConnectionIsLost(_ message: String) {
        errorMessage = message
        lostConnectionError = message
    }

    // Live again, the error is stale; a later failure that replaced it stays.
    mutating func clearLostConnectionError() {
        guard let lost = lostConnectionError else { return }
        if errorMessage == lost {
            errorMessage = nil
            errorQuery = nil
        }
        lostConnectionError = nil
    }
}
