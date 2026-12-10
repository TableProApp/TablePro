//
//  MainContentCoordinator+LostConnection.swift
//  TablePro
//

import Foundation

extension MainContentCoordinator {
    // A failure while the session is dead or redialing is the outage, not the statement.
    var connectionIsLost: Bool {
        guard let session = services.databaseManager.session(for: connectionId) else { return true }
        if session.driver?.hasLostConnection == true { return true }
        return session.liveness != .live
    }

    func clearLostConnectionErrors() {
        for index in tabManager.tabs.indices where tabManager.tabs[index].execution.lostConnectionError != nil {
            tabManager.mutate(at: index) { $0.execution.clearLostConnectionError() }
        }
    }
}
