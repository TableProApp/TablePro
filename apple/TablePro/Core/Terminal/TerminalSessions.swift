import Combine
import Foundation

// Every terminal tab's program, by the tab that shows it. Closing the tab ends it; the module going off or the app
// quitting ends them all. A client also ends with its connection, so the registry follows connection status only while
// a client runs.
@MainActor
final class TerminalSessions {
    static let shared = TerminalSessions()

    private var entries: [UUID: TerminalTabSession] = [:]
    private var statusChanges: AnyCancellable?
    private let events: AppEvents

    init(events: AppEvents = .shared) {
        self.events = events
    }

    var isEmpty: Bool {
        entries.isEmpty
    }

    var isFollowingConnections: Bool {
        statusChanges != nil
    }

    func register(_ session: TerminalTabSession) {
        entries[session.tabId]?.end()
        entries[session.tabId] = session
        followConnectionsWhileClientsRun()
    }

    func session(forTab tabId: UUID) -> TerminalTabSession? {
        entries[tabId]
    }

    func sessions(forConnection connectionId: UUID) -> [TerminalTabSession] {
        entries.values.filter { $0.kind.connectionId == connectionId }
    }

    func end(tabId: UUID) {
        entries.removeValue(forKey: tabId)?.end()
        followConnectionsWhileClientsRun()
    }

    func end(tabIds: [UUID]) {
        for tabId in tabIds {
            end(tabId: tabId)
        }
    }

    // Before the connection's transport goes. The tab stays, showing that its client ended.
    func end(connectionId: UUID) {
        for session in sessions(forConnection: connectionId) {
            session.endForDisconnect()
        }
    }

    // The module went off or the app is quitting. With `closingTabs`, every window drops its terminal tabs too.
    func endAll(closingTabs: Bool = false) {
        if closingTabs {
            for coordinator in MainContentCoordinator.activeCoordinators.values {
                coordinator.closeTerminalTabs()
            }
        }
        let ending = Array(entries.values)
        entries.removeAll()
        followConnectionsWhileClientsRun()
        for session in ending {
            session.end()
        }
    }

    private func followConnectionsWhileClientsRun() {
        let clients = entries.values.contains { $0.kind.connectionId != nil }
        switch (clients, statusChanges) {
        case (true, nil):
            statusChanges = events.connectionStatusChanged
                .receive(on: DispatchQueue.main)
                .sink { [weak self] change in
                    MainActor.assumeIsolated {
                        self?.connectionStatusChanged(change)
                    }
                }
        case (false, .some):
            statusChanges = nil
        default:
            return
        }
    }

    private func connectionStatusChanged(_ change: ConnectionStatusChange) {
        switch change.status {
        case .disconnected, .error:
            end(connectionId: change.connectionId)
        case .connected, .connecting:
            return
        }
    }
}
