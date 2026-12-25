//
//  LinkCredentials.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

// The passwords a link carried, held for the window's own connects: nothing else keeps them once the first one fails,
// as it does while the driver is missing.
internal struct LinkCredentials: Equatable {
    internal let password: String?
    internal let sshPassword: String?
    // Approved for the link's server alone, so a connection edited to dial another one gets neither.
    private let destination: String

    @MainActor
    internal init?(password: String?, sshPassword: String?, for connection: DatabaseConnection) {
        guard password != nil || sshPassword != nil else { return nil }
        self.password = password
        self.sshPassword = sshPassword
        self.destination = connection.dialedDestination.digest
    }

    @MainActor
    internal func matches(_ connection: DatabaseConnection) -> Bool {
        connection.dialedDestination.digest == destination
    }
}
