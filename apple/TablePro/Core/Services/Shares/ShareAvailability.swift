//
//  ShareAvailability.swift
//  TablePro
//

import AppKit

// Share links live on tablepro.app, and a company server keeps none, so while signed in to one no share command
// shows. Opening a tablepro.app link someone sent still works.
@MainActor
internal enum ShareAvailability {
    static var isAvailable: Bool {
        isAvailable(in: FeatureAccess.shared.state)
    }

    nonisolated static func isAvailable(in state: AccountState) -> Bool {
        state.server.isProduction
    }

    // Signed in where shared links live; a company sign-in is none.
    nonisolated static func isSignedIn(_ state: AccountState) -> Bool {
        state.isSignedIn && isAvailable(in: state)
    }
}
